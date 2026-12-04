// One page = one in-page agent (a Worker) + the page's WASM client bound to it through the
// production WorkerAgentTransport. The driver (run.mjs) calls window.e2e.* to act.
import initClient, * as client from './client-pkg/citadel_internal_service_wasm_client.js';
import { createAgentTransport } from './transport/agent-transport.js';
import { AgentLeaseHeldError, AgentStoreHeldError } from './transport/worker-agent.js';
import { StandbyAgent } from './transport/standby-agent.js';
import { handOverToInstalledAgent, mirrorInstalledAgent, exportAccountRecords, writerLease } from './transport/handover.js';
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

// Survives the client being moved between agents (handover.mjs): a closed stream is retried.
async function pump() {
    for (;;) {
        try { deliver(await client.next_message()); } catch { await new Promise((r) => setTimeout(r, 200)); }
    }
}

const HANDOVER_ANSWERS = ['AccountRecordsExported', 'AccountRecordsImported', 'WriterLeaseState', 'HandoverFailure'];
/** The page's WASM client as a HandoverPort: the answer is the one carrying the request's id. */
const clientPort = {
    async request(request) {
        const id = Object.values(request)[0].request_id;
        const answered = window.e2e.waitFor(HANDOVER_ANSWERS, 60_000, (m) => Object.values(m)[0].request_id === id);
        await client.send_direct_to_internal_service(request);
        return answered;
    },
};
const worker = () => new Worker('./worker/agent-worker.js', { type: 'module' });
const base = (agent) => { const { role, ...rest } = agent; return rest; };

const kind = (message) => Object.keys(message)[0];

window.e2e = {
    async start(agent, readyTimeoutMs) {
        window.e2e.agent = agent;
        await initClient();
        window.e2e.readyMs = readyTimeoutMs;
        const transport = createAgentTransport({ kind: 'worker', createWorker: worker, agent, readyTimeoutMs });
        try {
            await transport.connect(client);
        } catch (err) {
            // Another tab's agent holds this store: this page runs none (persist.mjs asserts it).
            if (err instanceof AgentStoreHeldError) return `store_held ${err.store}`;
            // The installed agent is the writer (handover.mjs asserts it).
            if (err instanceof AgentLeaseHeldError) return `lease_held ${err.reason}`;
            throw err;
        }
        window.e2e.transport = transport;
        void pump();
        return transport.kind;
    },
    /**
     * The page bound to the installed agent at `url` from the start, as a page that found one
     * running does; `agent` is the in-page agent it keeps as a standby and starts if that dies.
     */
    async bindInstalled(url, agent, readyTimeoutMs) {
        window.e2e.agent = agent;
        window.e2e.readyMs = readyTimeoutMs;
        await initClient();
        window.e2e.transport = createAgentTransport({ kind: 'loopback-websocket', url });
        await window.e2e.transport.connect(client);
        void pump();
    },
    /** The store this browser can keep an agent's accounts in, named `name`. */
    probe: (name) => probeAgentStore(navigator.storage, globalThis.indexedDB, name),
    persistence: () => storagePersistence(navigator.storage),
    async send(request) {
        await client.send_direct_to_internal_service(request);
    },
    /** The first response (already received or still to come) whose variant is in `kinds`. */
    waitFor(kinds, timeoutMs, also = () => true) {
        const match = (m) => kinds.includes(kind(m)) && also(m);
        const seen = responses.find(match);
        if (seen) return Promise.resolve(seen);
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error(`no ${kinds} within ${timeoutMs} ms; saw ${responses.map(kind)}`)), timeoutMs);
            waiters.push((m) => { if (!match(m)) return false; clearTimeout(timer); resolve(m); return true; });
        });
    },
    kinds: () => responses.map(kind),
    /** Browser to agent (production handOverToInstalledAgent), the client moved to `url`. */
    async handOver(url, leaseTtlMs) {
        const done = await handOverToInstalledAgent({
            inPage: clientPort,
            endInPage: async () => { await client.close_connection(); await window.e2e.transport.close(); },
            bindInstalled: async () => {
                window.e2e.transport = createAgentTransport({ kind: 'loopback-websocket', url });
                await window.e2e.transport.reconnect(client);
                return clientPort;
            },
            startStandby: async () => {
                window.e2e.standby = await StandbyAgent.start(worker, base(window.e2e.agent), window.e2e.readyMs);
                return window.e2e.standby;
            },
            leaseTtlMs: BigInt(leaseTtlMs),
        });
        return { lease: done.lease, written: done.written.map((key) => JSON.stringify(key, (_, v) => (typeof v === 'bigint' ? v.toString() : v))) };
    },
    mirror: (leaseTtlMs) => mirrorInstalledAgent(clientPort, window.e2e.standby, BigInt(leaseTtlMs)),
    standbyLease: () => writerLease(window.e2e.standby),
    /** The generation of each record `which` ('client' or 'standby') holds, by key. */
    async generations(which) {
        const records = await exportAccountRecords(which === 'client' ? clientPort : window.e2e.standby, null);
        return Object.fromEntries(records.records.map((r) => [JSON.stringify(r.key, (_, v) => (typeof v === 'bigint' ? v.toString() : v)),
            `${r.generation.lease}.${r.generation.seq}`]));
    },
    /** Agent to browser after the agent died: the standby ends and the active agent starts. */
    async takeOver() {
        window.e2e.standby.close('taking over');
        await client.close_connection().catch(() => {});
        window.e2e.transport = createAgentTransport({ kind: 'worker', createWorker: worker, agent: window.e2e.agent, readyTimeoutMs: window.e2e.readyMs });
        try {
            await window.e2e.transport.reconnect(client);
        } catch (err) {
            if (err instanceof AgentLeaseHeldError) return `lease_held ${err.reason}`;
            throw err;
        }
        return 'worker';
    },
    /** Binds the client to the installed agent at `url` again (after a refused takeover). */
    async rebind(url) {
        window.e2e.transport = createAgentTransport({ kind: 'loopback-websocket', url });
        await window.e2e.transport.reconnect(client);
    },
    /** Starts a standby again (after a refused takeover, say). */
    async restartStandby() {
        window.e2e.standby = await StandbyAgent.start(worker, base(window.e2e.agent), window.e2e.readyMs);
    },
    /** Drops the answers of variant `k` received so far, so a later `waitFor` sees the next. */
    forget(k) {
        for (let i = responses.length - 1; i >= 0; i -= 1) if (kind(responses[i]) === k) responses.splice(i, 1);
    },
};
show('page loaded');
