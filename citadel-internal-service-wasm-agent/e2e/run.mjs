// Two pages, each with its own in-page agent, against the SDK's wasm_test_server:
// register + connect both (C2S over WebSocket from inside the Worker), then P2P register,
// P2P connect and one message alice -> bob. Prints each step; exits non-zero on failure.
//
// Usage: PLAYWRIGHT_FROM=<a package.json beside node_modules/playwright> \
//        node run.mjs <page origin> <server ws addr> <chromium|webkit>
import { createRequire } from 'node:module';

const [origin, server, engine] = process.argv.slice(2);
const from = process.env.PLAYWRIGHT_FROM;
if (!origin || !server || !engine || !from) throw new Error('usage: PLAYWRIGHT_FROM=... node run.mjs <origin> <server> <engine>');
const playwright = createRequire(from)('playwright');

// Test bounds (PCND): generous for a debug server on a loaded machine.
const READY_MS = 60_000;
const STEP_MS = 90_000;
// How long to watch, after the message, for the relayed path to upgrade to a direct one.
const UPGRADE_WATCH_MS = 30_000;
const AGENT = {
    stun_servers: ['127.0.0.1:25530', '127.0.0.1:25531', '127.0.0.1:25532'],
    backend: 'in_memory',
    server_certificate: 'self_signed_accepted',
};
const SECURITY = {
    security_level: 'Standard',
    secrecy_mode: 'BestEffort',
    crypto_params: { encryption_algorithm: 'AES_GCM_256', kem_algorithm: 'MlKem768Fips203', sig_algorithm: 'None' },
    header_obfuscator_settings: 'Disabled',
};
const stamp = Date.now();
const t0 = Date.now();
const step = (who, what) => console.log(`[+${((Date.now() - t0) / 1000).toFixed(1)}s] ${who}: ${what}`);

async function act(page, request) {
    // Requests are built in the page so u64 fields are real BigInts there.
    await page.evaluate(([src]) => window.e2e.send((0, eval)(`(${src})`)()), [request]);
}
async function waitFor(page, kinds) {
    return page.evaluate(([k, ms]) => window.e2e.waitFor(k, ms).then((m) =>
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
    expect(await waitFor(page, ['RegisterSuccess', 'RegisterFailure']), 'RegisterSuccess', name, 'Register');
    const connected = expect(await waitFor(page, ['ConnectSuccess', 'ConnectFailure']), 'ConnectSuccess', name, 'Connect');
    step(name, `cid ${connected.cid}`);
    return connected.cid;
}

const browser = await playwright[engine].launch();
let failed = false;
try {
    const context = await browser.newContext();
    const pages = { alice: await context.newPage(), bob: await context.newPage() };
    for (const [name, page] of Object.entries(pages)) {
        page.on('console', (m) => { if (/fatal|panic|error/i.test(m.text())) console.log(`  ${name} console: ${m.text().slice(0, 300)}`); });
        page.on('worker', (w) => w.on('console', (m) => { if (/ERROR|WARN|fatal|panic|\[PeerPath\]/.test(m.text())) console.log(`  ${name} agent: ${m.text().slice(0, 300)}`); }));
        await page.goto(`${origin}/e2e/index.html`);
        const kind = await page.evaluate(([a, ms]) => window.e2e.start(a, ms), [AGENT, READY_MS]);
        step(name, `agent ready over the ${kind} transport`);
    }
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
    step('alice', `P2P path: ${JSON.stringify(connected.path)}`);

    await act(pages.alice, `() => ({ Message: { request_id: crypto.randomUUID(), cid: ${alice}n, peer_cid: ${bob}n,
        message: Array.from(new TextEncoder().encode('hello from a worker agent')), security_level: 'Standard' } })`);
    const note = expect(await waitFor(pages.bob, ['MessageNotification']), 'MessageNotification', 'bob', 'Message arrives');
    const text = new TextDecoder().decode(Uint8Array.from(Object.values(note.message)));
    step('bob', `received "${text}" from cid ${note.peer_cid}`);
    if (text !== 'hello from a worker agent') throw new Error(`wrong message body: ${text}`);

    await act(pages.bob, `() => ({ Message: { request_id: crypto.randomUUID(), cid: ${bob}n, peer_cid: ${alice}n,
        message: Array.from(new TextEncoder().encode('and back')), security_level: 'Standard' } })`);
    const back = expect(await waitFor(pages.alice, ['MessageNotification']), 'MessageNotification', 'alice', 'reply arrives');
    step('alice', `received "${new TextDecoder().decode(Uint8Array.from(Object.values(back.message)))}"`);

    step('both', `watching ${UPGRADE_WATCH_MS / 1000}s for a direct-path upgrade`);
    await new Promise((r) => setTimeout(r, UPGRADE_WATCH_MS));
    for (const [name, page] of Object.entries(pages)) step(name, `responses: ${(await page.evaluate(() => window.e2e.kinds())).join(', ')}`);
} catch (err) {
    failed = true;
    console.log(`FAILED: ${err.message}`);
} finally {
    await browser.close();
}
process.exit(failed ? 1 : 0);
