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

const channelMessages = { reliable: 0, unreliable: 0 };
function countChannels(pc) {
    const count = (dc) => dc.addEventListener('message', () => {
        channelMessages[dc.label === 'citadel-udp' ? 'unreliable' : 'reliable'] += 1;
    });
    const create = pc.createDataChannel.bind(pc);
    pc.createDataChannel = (label, init) => { const dc = create(label, init); count(dc); return dc; };
    pc.addEventListener('datachannel', (event) => count(event.channel));
    return pc;
}

/** The P2P path a response reports, if it reports one. */
function pathOf(message) {
    const body = message[kind(message)];
    return (kind(message) === 'PeerConnectSuccess' || kind(message) === 'PeerPathChangedNotification') ? body.path : undefined;
}

window.e2e = {
    async start(agent, readyTimeoutMs) {
        window.e2e.agent = agent;
        await initClient();
        // The page holds the agent's RTCPeerConnections when the agent asks for a page host.
        // Each data channel's inbound messages are counted, as evidence of which path carried bytes.
        const rtcPageHost = agent.webrtc === 'page_host'
            ? {
                createPeerConnection: (config) => countChannels(new RTCPeerConnection(config)),
                createMessageChannel: () => new MessageChannel(),
            }
            : null;
        const transport = createAgentTransport({
            kind: 'worker',
            createWorker: () => new Worker('./worker/agent-worker.js', { type: 'module' }),
            agent,
            readyTimeoutMs,
            rtcPageHost,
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
    /** The first response of variant `k` at or after index `from` in the order received. */
    waitForNth(k, from, timeoutMs) {
        const seen = responses.slice(from).find((m) => kind(m) === k);
        if (seen) return Promise.resolve(seen);
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error(`no ${k} after #${from} within ${timeoutMs} ms`)), timeoutMs);
            waiters.push((m) => {
                if (kind(m) !== k || responses.indexOf(m) < from) return false;
                clearTimeout(timer);
                resolve(m);
                return true;
            });
        });
    },
    kinds: () => responses.map(kind),
    /** Drops the answers of variant `k` received so far, so a later `waitFor` sees the next. */
    forget(k) {
        for (let i = responses.length - 1; i >= 0; i -= 1) if (kind(responses[i]) === k) responses.splice(i, 1);
    },
    /** Every P2P path reported so far, in order. */
    paths: () => responses.map(pathOf).filter((p) => p !== undefined),
    channelMessages: () => ({ ...channelMessages }),
};
show('page loaded');
