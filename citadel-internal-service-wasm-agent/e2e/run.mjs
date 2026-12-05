// Two pages, each with its own in-page agent (a Worker), against examples/e2e_server.rs:
// register + connect both (C2S from inside the Worker), P2P register, P2P connect, a message
// each way, then the P2P path: `direct` once the page-held WebRTC bridge has punched through,
// or `server_relay` when there is none. Prints each step; exits non-zero on failure.
//
// Usage: PLAYWRIGHT_FROM=<a package.json beside node_modules/playwright> node run.mjs \
//   <page origin> <server: ip:port | wss://host:port/> <chromium|webkit> \
//   --webrtc page_host|none --expect direct|relay --certificate required|self_signed_accepted \
//   --stun <a:1,b:2,c:3> [--resolve <host>] [--trust-spki <base64 sha256 of the cert's SPKI>]
//   [--blackhole none|from-start|after-direct]  (default none: the page channels drop every send
//                           from the start, or once the path has gone direct)
//   [--ignore-tls-errors]  (WebKit has neither of the two above: this turns certificate checks off
//                           for the whole context, so a WebKit run proves the dial, not the check)
import { createRequire } from 'node:module';
import { parseArgs } from 'node:util';
import { DIRECT_PATH } from './drive.mjs';

const { positionals, values: opt } = parseArgs({
    allowPositionals: true,
    options: {
        webrtc: { type: 'string' }, expect: { type: 'string' }, certificate: { type: 'string' },
        stun: { type: 'string' }, resolve: { type: 'string' }, 'trust-spki': { type: 'string' },
        'ignore-tls-errors': { type: 'boolean' },
        blackhole: { type: 'string' },
    },
});
const [origin, server, engine] = positionals;
const from = process.env.PLAYWRIGHT_FROM;
const oneOf = (name, allowed) => {
    if (!allowed.includes(opt[name])) throw new Error(`--${name} must be one of ${allowed.join(', ')} (got ${opt[name]})`);
    return opt[name];
};
if (!origin || !server || !engine || !from || !opt.stun) throw new Error('see the usage at the top of run.mjs');
const webrtc = oneOf('webrtc', ['page_host', 'none']);
const expectPath = oneOf('expect', ['direct', 'relay']);
const certificate = oneOf('certificate', ['required', 'self_signed_accepted']);
opt.blackhole ??= 'none';
const blackhole = oneOf('blackhole', ['none', 'from-start', 'after-direct']);
if (blackhole === 'from-start' && expectPath !== 'relay') throw new Error('--blackhole from-start can only --expect relay');
if (blackhole === 'after-direct' && expectPath !== 'direct') throw new Error('--blackhole after-direct needs --expect direct first');
const playwright = createRequire(from)('playwright');

// Test bounds (PCND): generous for a debug server on a loaded machine.
const READY_MS = 60_000;
const STEP_MS = 90_000;
// How long the path may take to become direct, and how long a relayed one is watched.
const PATH_MS = 60_000;
// Memory holds no lock (so the wait is never reached), and the only agent's lease is claimed over
// a store memory never shares.
const AGENT = { stun_servers: opt.stun.split(','), backend: { kind: 'in_memory' }, server_certificate: certificate,
    store_lock_wait_ms: 1000, role: { kind: 'active', lease_ttl_ms: 15_000 }, webrtc, direct_path: DIRECT_PATH };
const SECURITY = {
    security_level: 'Standard',
    secrecy_mode: 'BestEffort',
    crypto_params: { encryption_algorithm: 'AES_GCM_256', kem_algorithm: 'MlKem768Fips203', sig_algorithm: 'None' },
    header_obfuscator_settings: 'Disabled',
};
const stamp = Date.now();
const t0 = Date.now();
const step = (who, what) => console.log(`[+${((Date.now() - t0) / 1000).toFixed(1)}s] ${who}: ${what}`);
const tryEval = (page, fn, arg) => page.evaluate(fn, arg);

async function act(page, request) {
    // Requests are built in the page so u64 fields are real BigInts there.
    await tryEval(page, ([src]) => window.e2e.send((0, eval)(`(${src})`)()), [request]);
}
async function waitFor(page, kinds) {
    return tryEval(page, ([k, ms]) => window.e2e.waitFor(k, ms).then((m) =>
        JSON.stringify(m, (_, v) => (typeof v === 'bigint' ? v.toString() : v))), [kinds, STEP_MS]).then(JSON.parse);
}
const variant = (m) => Object.keys(m)[0];
const expect = (m, ok, who, what) => {
    if (variant(m) !== ok) throw new Error(`${who} ${what}: ${JSON.stringify(m)}`);
    step(who, `${what} -> ${ok}`);
    return m[ok];
};

async function account(page, name) {
    const username = `${name}${stamp}`;
    await act(page, `() => ({ Register: { request_id: crypto.randomUUID(), server_addr: ${JSON.stringify(server)},
        full_name: ${JSON.stringify(name)}, username: ${JSON.stringify(username)},
        proposed_password: Array.from(new TextEncoder().encode('test12345')), connect_after_register: true,
        session_security_settings: ${JSON.stringify(SECURITY)}, server_password: null } })`);
    expect(await waitFor(page, ['RegisterSuccess', 'RegisterFailure']), 'RegisterSuccess', name, `Register at ${server}`);
    const connected = expect(await waitFor(page, ['ConnectSuccess', 'ConnectFailure']), 'ConnectSuccess', name, 'Connect');
    step(name, `cid ${connected.cid}`);
    return connected.cid;
}

async function message(fromPage, toPage, fromName, toName, fromCid, toCid, text) {
    const before = (await tryEval(toPage, () => window.e2e.kinds())).length;
    await act(fromPage, `() => ({ Message: { request_id: crypto.randomUUID(), cid: ${fromCid}n, peer_cid: ${toCid}n,
        message: Array.from(new TextEncoder().encode(${JSON.stringify(text)})), security_level: 'Standard' } })`);
    const got = await tryEval(toPage, ([n, ms]) => window.e2e.waitForNth('MessageNotification', n, ms).then((m) =>
        new TextDecoder().decode(Uint8Array.from(Object.values(m.MessageNotification.message)))), [before, STEP_MS]);
    if (got !== text) throw new Error(`${toName} received "${got}", expected "${text}"`);
    step(toName, `received "${got}" from ${fromName}`);
}

const pathsOf = (page) => tryEval(page, () => window.e2e.paths());
/** Until every page's latest reported path is `want`. */
async function awaitLatest(pages, want) {
    const deadline = Date.now() + PATH_MS;
    for (;;) {
        const paths = Object.fromEntries(await Promise.all(Object.entries(pages).map(async ([n, p]) => [n, await pathsOf(p)])));
        if (Object.values(paths).every((ps) => ps.at(-1) === want)) return paths;
        if (Date.now() > deadline) throw new Error(`the path never became ${want} within ${PATH_MS} ms: ${JSON.stringify(paths)}`);
        await new Promise((r) => setTimeout(r, 500));
    }
}
async function awaitPaths(pages, want) {
    const deadline = Date.now() + PATH_MS;
    for (;;) {
        const paths = Object.fromEntries(await Promise.all(Object.entries(pages).map(async ([n, p]) => [n, await pathsOf(p)])));
        const direct = Object.values(paths).every((ps) => ps.includes('direct'));
        const anyDirect = Object.values(paths).some((ps) => ps.includes('direct'));
        if (want === 'direct' && direct) return paths;
        if (want === 'relay' && anyDirect) throw new Error(`expected the relay, but a path went direct: ${JSON.stringify(paths)}`);
        if (Date.now() > deadline) {
            if (want === 'relay') return paths;
            throw new Error(`the P2P path never went direct within ${PATH_MS} ms; it stayed ${JSON.stringify(paths)}`);
        }
        await new Promise((r) => setTimeout(r, 500));
    }
}

const args = [];
if (engine === 'chromium' && opt.resolve) args.push(`--host-resolver-rules=MAP ${opt.resolve} 127.0.0.1`);
if (engine === 'chromium' && opt['trust-spki']) args.push(`--ignore-certificate-errors-spki-list=${opt['trust-spki']}`);
const browser = await playwright[engine].launch({ args });
let failed = false;
try {
    const context = await browser.newContext({ ignoreHTTPSErrors: opt['ignore-tls-errors'] === true });
    const pages = { alice: await context.newPage(), bob: await context.newPage() };
    for (const [name, page] of Object.entries(pages)) {
        page.on('console', (m) => { if (/fatal|panic|error|bridge/i.test(m.text())) console.log(`  ${name} console: ${m.text().slice(0, 300)}`); });
        page.on('worker', (w) => w.on('console', (m) => { if (/ERROR|WARN|fatal|panic|\[PeerPath\]|bridge/.test(m.text())) console.log(`  ${name} agent: ${m.text().slice(0, 300)}`); }));
        await page.goto(`${origin}/e2e/index.html`);
        const kind = await tryEval(page, ([a, ms]) => window.e2e.start(a, ms), [AGENT, READY_MS]);
        step(name, `agent ready over the ${kind} transport (webrtc ${webrtc}, certificate ${certificate})`);
        if (blackhole === 'from-start') await tryEval(page, () => window.e2e.blackhole(true));
    }
    if (blackhole === 'from-start') step('both', 'the page-held data channels drop every send from the start');
    const alice = await account(pages.alice, 'alice');
    const bob = await account(pages.bob, 'bob');

    await act(pages.alice, `() => ({ PeerRegister: { request_id: crypto.randomUUID(), cid: ${alice}n, peer_cid: ${bob}n,
        session_security_settings: ${JSON.stringify(SECURITY)}, connect_after_register: false, peer_session_password: null } })`);
    expect(await waitFor(pages.bob, ['PeerRegisterNotification']), 'PeerRegisterNotification', 'bob', 'PeerRegister arrives');
    await act(pages.bob, `() => ({ PeerRegisterRespond: { request_id: crypto.randomUUID(), cid: ${bob}n, peer_cid: ${alice}n, accept: true } })`);
    expect(await waitFor(pages.alice, ['PeerRegisterSuccess', 'PeerRegisterFailure']), 'PeerRegisterSuccess', 'alice', 'PeerRegister');

    await act(pages.alice, `() => ({ PeerConnect: { request_id: crypto.randomUUID(), cid: ${alice}n, peer_cid: ${bob}n, udp_mode: 'Disabled',
        session_security_settings: ${JSON.stringify(SECURITY)}, peer_session_password: null, turn: null } })`);
    expect(await waitFor(pages.bob, ['PeerConnectNotification']), 'PeerConnectNotification', 'bob', 'PeerConnect arrives');
    await act(pages.bob, `() => ({ PeerConnectAccept: { request_id: crypto.randomUUID(), cid: ${bob}n, peer_cid: ${alice}n, accept: true,
        udp_mode: 'Disabled', session_security_settings: ${JSON.stringify(SECURITY)}, peer_session_password: null, turn: null } })`);
    const connected = expect(await waitFor(pages.alice, ['PeerConnectSuccess', 'PeerConnectFailure']), 'PeerConnectSuccess', 'alice', 'PeerConnect');
    step('alice', `P2P path at connect: ${JSON.stringify(connected.path)}`);

    await message(pages.alice, pages.bob, 'alice', 'bob', alice, bob, 'hello from a worker agent');
    await message(pages.bob, pages.alice, 'bob', 'alice', bob, alice, 'and back');

    step('both', `expecting the path to be ${expectPath} (bounded at ${PATH_MS / 1000}s)`);
    const paths = await awaitPaths(pages, expectPath);
    step('both', `paths reported: ${JSON.stringify(paths)}`);

    const before = await tryEval(pages.bob, () => window.e2e.channelMessages());
    await message(pages.alice, pages.bob, 'alice', 'bob', alice, bob, `after the path settled (${expectPath})`);
    await message(pages.bob, pages.alice, 'bob', 'alice', bob, alice, 'and back again');
    for (const [name, page] of Object.entries(pages)) {
        step(name, `page-held data channel messages received: ${JSON.stringify(await tryEval(page, () => window.e2e.channelMessages()))}`);
    }
    const after = await tryEval(pages.bob, () => window.e2e.channelMessages());
    if (expectPath === 'direct' && after.reliable <= before.reliable) {
        throw new Error('the path reports direct, but no bytes crossed the page-held data channel');
    }
    if (expectPath === 'relay' && after.reliable !== 0) throw new Error('relay expected, yet a data channel carried bytes');

    if (blackhole === 'after-direct') {
        for (const page of Object.values(pages)) await tryEval(page, () => window.e2e.blackhole(true));
        step('both', 'the page-held data channels now drop every send; the channels stay open');
        await message(pages.alice, pages.bob, 'alice', 'bob', alice, bob, 'sent into the blackhole');
        await message(pages.bob, pages.alice, 'bob', 'alice', bob, alice, 'and back into it');
        step('both', `demoted: ${JSON.stringify(await awaitLatest(pages, 'server_relay'))}`);
        await message(pages.alice, pages.bob, 'alice', 'bob', alice, bob, 'after the demotion');
        await message(pages.bob, pages.alice, 'bob', 'alice', bob, alice, 'and back after it');
        for (const [name, page] of Object.entries(pages)) {
            const received = await tryEval(page, () => window.e2e.kinds().filter((k) => k === 'MessageNotification').length);
            if (received !== 4) throw new Error(`${name} holds ${received} messages, expected exactly 4 (none lost, none twice)`);
        }
    }
    step('both', `PASS: ${expectPath}${blackhole === 'none' ? '' : ` (blackhole ${blackhole})`}`);
} catch (err) {
    failed = true;
    console.log(`FAILED: ${err.message}`);
} finally {
    await browser.close();
}
process.exit(failed ? 1 : 0);
