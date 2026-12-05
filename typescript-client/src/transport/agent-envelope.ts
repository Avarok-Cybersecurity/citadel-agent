/**
 * The postMessage envelope between the page and the in-page agent's worker. Mirrors
 * `envelope.rs` in citadel-internal-service-wasm-agent; a frame's `data` is the same
 * InternalServicePayload JSON a loopback WebSocket carries as a text message.
 */
import type { InPageAgentConfig } from './agent-transport.js';

export type PageToAgent =
    /** `rtc_port` (a transferred MessagePort) exactly when `config.webrtc` is `page_host`. */
    | { kind: 'start'; config: InPageAgentConfig; rtc_port?: unknown }
    | { kind: 'frame'; data: string };

export type AgentToPage =
    | { kind: 'ready' }
    | { kind: 'frame'; data: string }
    | { kind: 'fatal'; reason: string }
    /** Another agent in this origin holds the store; this one never started. */
    | { kind: 'store_held'; store: string };

/** `message` as an AgentToPage, or `null` when it is not one. */
export function parseAgentMessage(message: unknown): AgentToPage | null {
    if (typeof message !== 'object' || message === null) return null;
    const m = message as Record<string, unknown>;
    switch (m.kind) {
        case 'ready':
            return { kind: 'ready' };
        case 'frame':
            return typeof m.data === 'string' ? { kind: 'frame', data: m.data } : null;
        case 'fatal':
            return typeof m.reason === 'string' ? { kind: 'fatal', reason: m.reason } : null;
        case 'store_held':
            return typeof m.store === 'string' ? { kind: 'store_held', store: m.store } : null;
        default:
            return null;
    }
}
