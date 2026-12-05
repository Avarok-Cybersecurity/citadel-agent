/**
 * The in-page agent: wasm32 in a dedicated Worker this page owns, reached by postMessage.
 *
 * Start-up: the worker is created, sent `{kind:'start', config}`, and must answer
 * `{kind:'ready'}` within the configured bound, or a `{kind:'fatal'}` that fails start-up.
 * After that it carries frames until it reports fatal, errors, or sends anything outside
 * the envelope, each of which closes the port and is reported to the WASM client.
 */
import type {
    AgentFramePort,
    AgentTransport,
    InPageAgentConfig,
    WasmTransportBindings,
    WorkerLike,
} from './agent-transport.js';
import { parseAgentMessage, type PageToAgent } from './agent-envelope.js';
import { RtcPageHost } from './rtc-page-host.js';
import type { RtcPageHostDeps } from './rtc-page-types.js';

/**
 * Another tab's agent holds the store this one was to run over. Only one agent may run per
 * store, so this tab reaches that agent through the tab that holds it, as a follower does.
 */
export class AgentStoreHeldError extends Error {
    constructor(readonly store: string) {
        super(`another tab's agent holds the store ${store}`);
        this.name = 'AgentStoreHeldError';
    }
}

/**
 * The installed agent holds an unexpired writer lease over this browser store
 * (citadel-internal-service docs/AGENT-HANDOVER.md): the page reaches the installed agent instead.
 */
export class AgentLeaseHeldError extends Error {
    constructor(readonly reason: string) {
        super(`the installed agent is the writer: ${reason}`);
        this.name = 'AgentLeaseHeldError';
    }
}

/** One live worker agent, as the frame duplex the WASM client attaches to. */
class WorkerFramePort implements AgentFramePort {
    private onFrame: ((frame: string) => void) | null = null;
    private onClose: ((reason: string) => void) | null = null;
    private readonly held: string[] = [];
    private closedWith: string | null = null;

    constructor(
        private readonly worker: WorkerLike,
        private readonly rtcHost: RtcPageHost | null,
    ) {}

    get closed(): boolean {
        return this.closedWith !== null;
    }

    send(frame: string): void {
        if (this.closedWith !== null) {
            throw new Error(`the in-page agent is closed: ${this.closedWith}`);
        }
        const message: PageToAgent = { kind: 'frame', data: frame };
        this.worker.postMessage(message, []);
    }

    attach(onFrame: (frame: string) => void, onClose: (reason: string) => void): void {
        this.onFrame = onFrame;
        this.onClose = onClose;
        for (const frame of this.held.splice(0)) onFrame(frame);
        if (this.closedWith !== null) onClose(this.closedWith);
    }

    detach(): void {
        this.onFrame = null;
        this.onClose = null;
    }

    deliver(frame: string): void {
        if (this.onFrame) this.onFrame(frame);
        else this.held.push(frame);
    }

    close(reason: string): void {
        if (this.closedWith !== null) return;
        this.closedWith = reason;
        this.worker.terminate();
        this.rtcHost?.close();
        this.onClose?.(reason);
    }
}

export class WorkerAgentTransport implements AgentTransport {
    readonly kind = 'worker' as const;
    private port: WorkerFramePort | null = null;

    constructor(
        private readonly createWorker: () => WorkerLike,
        private readonly agent: InPageAgentConfig,
        private readonly readyTimeoutMs: number,
        private readonly rtcPageHost: RtcPageHostDeps | null,
    ) {}

    async connect(wasm: WasmTransportBindings): Promise<void> {
        this.port = await this.start();
        await wasm.init_with_port(this.port);
    }

    /** The same agent while it lives (its sessions are in it); a fresh one once it has died. */
    async reconnect(wasm: WasmTransportBindings): Promise<void> {
        if (this.port === null || this.port.closed) {
            this.port = await this.start();
        }
        await wasm.restart_with_port(this.port);
    }

    /** Ends the worker; a later `reconnect` starts a fresh agent. */
    async close(): Promise<void> {
        this.port?.close('the page closed the in-page agent');
    }

    private start(): Promise<WorkerFramePort> {
        const worker = this.createWorker();
        // The agent's WebRTC bridge: this page holds its peer connections (rtc-page-host.ts).
        const deps = this.rtcPageHost;
        const bridge = deps === null ? null : deps.createMessageChannel();
        const host = deps === null || bridge === null
            ? null
            : new RtcPageHost(bridge.port1, (config) => deps.createPeerConnection(config));
        const port = new WorkerFramePort(worker, host);
        return new Promise<WorkerFramePort>((resolve, reject) => {
            let ready = false;
            const fail = (reason: string, error?: Error) => {
                clearTimeout(timer);
                port.close(reason);
                reject(error ?? new Error(`in-page agent failed to start: ${reason}`));
            };
            const timer = setTimeout(
                () => fail(`not ready within ${this.readyTimeoutMs} ms`),
                this.readyTimeoutMs,
            );
            worker.onerror = (event) => {
                const reason = `worker error: ${event.message ?? 'unknown'}`;
                if (ready) port.close(reason);
                else fail(reason);
            };
            worker.onmessage = (event) => {
                const message = parseAgentMessage(event.data);
                if (message === null) {
                    const reason = 'the agent sent a message outside the envelope';
                    if (ready) port.close(reason);
                    else fail(reason);
                } else if (message.kind === 'fatal') {
                    if (ready) port.close(message.reason);
                    else fail(message.reason);
                } else if (message.kind === 'store_held') {
                    const error = new AgentStoreHeldError(message.store);
                    if (ready) port.close(error.message);
                    else fail(error.message, error);
                } else if (message.kind === 'lease_held') {
                    const error = new AgentLeaseHeldError(message.reason);
                    if (ready) port.close(error.message);
                    else fail(error.message, error);
                } else if (message.kind === 'handover') {
                    const reason = 'an active agent answered as a standby';
                    if (ready) port.close(reason);
                    else fail(reason);
                } else if (message.kind === 'ready') {
                    ready = true;
                    clearTimeout(timer);
                    resolve(port);
                } else {
                    port.deliver(message.data);
                }
            };
            if (bridge === null) {
                const start: PageToAgent = { kind: 'start', config: this.agent };
                worker.postMessage(start, []);
            } else {
                const start: PageToAgent = { kind: 'start', config: this.agent, rtc_port: bridge.port2 };
                worker.postMessage(start, [bridge.port2]);
            }
        });
    }
}
