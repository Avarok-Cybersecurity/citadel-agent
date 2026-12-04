// Two pages, each with its own in-page agent, against the SDK's wasm_test_server:
// register + connect both (C2S over WebSocket from inside the Worker), then P2P register,
// P2P connect and one message alice -> bob. Prints each step; exits non-zero on failure.
//
// Usage: PLAYWRIGHT_FROM=<a package.json beside node_modules/playwright> \
//        node run.mjs <page origin> <server ws addr> <chromium|webkit>
import { account, act, expect, openAgent, pair, playwrightFrom, step, waitFor as waitForWithin } from './drive.mjs';

const [origin, server, engine] = process.argv.slice(2);
if (!origin || !server || !engine) throw new Error('usage: PLAYWRIGHT_FROM=... node run.mjs <origin> <server> <engine>');
const playwright = playwrightFrom(process.env.PLAYWRIGHT_FROM);

// Test bounds (PCND): generous for a debug server on a loaded machine.
const READY_MS = 60_000;
const STEP_MS = 90_000;
// How long to watch, after the message, for the relayed path to upgrade to a direct one.
const UPGRADE_WATCH_MS = 30_000;
const AGENT = {
    stun_servers: ['127.0.0.1:25530', '127.0.0.1:25531', '127.0.0.1:25532'],
    backend: { kind: 'in_memory' },
    server_certificate: 'self_signed_accepted',
    // Memory holds no lock, so the wait is never reached.
    store_lock_wait_ms: 1000,
    // The only agent: its lease is claimed over a store memory never shares.
    role: { kind: 'active', lease_ttl_ms: 15_000 },
};
const stamp = Date.now();
const waitFor = (page, kinds) => waitForWithin(page, kinds, STEP_MS);

const browser = await playwright[engine].launch();
let failed = false;
try {
    const context = await browser.newContext();
    const pages = {};
    for (const name of ['alice', 'bob']) pages[name] = (await openAgent(context, origin, name, AGENT, READY_MS)).page;
    const alice = await account(pages.alice, server, 'alice', `alice${stamp}`, null, STEP_MS);
    const bob = await account(pages.bob, server, 'bob', `bob${stamp}`, null, STEP_MS);
    const connected = await pair({ name: 'alice', page: pages.alice, cid: alice }, { name: 'bob', page: pages.bob, cid: bob }, STEP_MS);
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
