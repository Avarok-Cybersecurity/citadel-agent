// One page = one in-page agent (a Worker) + the page's WASM client bound to it through the
// production WorkerAgentTransport. The driver (run.mjs) calls window.e2e.* to act.
import initClient, * as client from './client-pkg/citadel_internal_service_wasm_client.js';
import { createAgentTransport } from './transport/agent-transport.js';
import { AgentStoreHeldError } from './transport/worker-agent.js';
import { probeAgentStore, storagePersistence } from './transport/agent-store.js';

const responses = [];
const waiters = [];
const show = (line) => { document.getElementById('log').textContent += `${line}\n`; };

globalThis.onWasmWebSocketDisconnected = (reason) => show(`DISCONNECTED ${reason}`);
globalThis.wasmDebugLog = (s) => console.debug(s);

function deliver(message) {
    responses.push(message);
    for (const w of waiters.splice(0)) if (!w(message)) waiters.push(w);
}

async function pump() {
    for (;;) deliver(await client.next_message());
}

const kind = (message) => Object.keys(message)[0];

window.e2e = {
    async start(agent, readyTimeoutMs) {
        window.e2e.agent = agent;
        await initClient();
        const transport = createAgentTransport({
            kind: 'worker',
            createWorker: () => new Worker('./worker/agent-worker.js', { type: 'module' }),
            agent,
            readyTimeoutMs,
        });
        try {
            await transport.connect(client);
        } catch (err) {
            // Another tab's agent holds this store: this page runs none (persist.mjs asserts it).
            if (err instanceof AgentStoreHeldError) return `store_held ${err.store}`;
            throw err;
        }
        void pump();
        return transport.kind;
    },
    /** The store this browser can keep an agent's accounts in, named `name`. */
    probe: (name) => probeAgentStore(navigator.storage, globalThis.indexedDB, name),
    persistence: () => storagePersistence(navigator.storage),
    async send(request) {
        await client.send_direct_to_internal_service(request);
    },
    /** The first response (already received or still to come) whose variant is in `kinds`. */
    waitFor(kinds, timeoutMs) {
        const match = (m) => kinds.includes(kind(m));
        const seen = responses.find(match);
        if (seen) return Promise.resolve(seen);
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error(`no ${kinds} within ${timeoutMs} ms; saw ${responses.map(kind)}`)), timeoutMs);
            waiters.push((m) => { if (!match(m)) return false; clearTimeout(timer); resolve(m); return true; });
        });
    },
    kinds: () => responses.map(kind),
    /** Drops the answers of variant `k` received so far, so a later `waitFor` sees the next. */
    forget(k) {
        for (let i = responses.length - 1; i >= 0; i -= 1) if (kind(responses[i]) === k) responses.splice(i, 1);
    },
};
show('page loaded');
