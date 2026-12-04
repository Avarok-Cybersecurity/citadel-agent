// NOTE: CitadelClient is Node.js-only (uses 'ws' package) and should NOT be exported
// for browser environments. Use InternalServiceWasmClient instead.
// To use CitadelClient in Node.js, import directly: import { CitadelClient } from './CitadelClient'

// Export the WASM-based client for browser environments
export { InternalServiceWasmClient } from './InternalServiceWasmClient.js';
export { loadWasmModule } from './wasm-module.js';
export { createAgentTransport } from './transport/agent-transport.js';
export { AgentStoreHeldError } from './transport/worker-agent.js';
export { probeAgentStore, requestPersistentStorage, storagePersistence } from './transport/agent-store.js';
export type { StoragePersistence, StorageProbeSurface, PersistenceSurface, IndexedDbSurface } from './transport/agent-store.js';
export type {
    AgentTransport,
    AgentTransportConfig,
    AgentTransportKind,
    AgentFramePort,
    AgentStoreChoice,
    InPageAgentConfig,
    WasmTransportBindings,
    WorkerLike,
} from './transport/agent-transport.js';
export type {
    WasmClientConfig,
    WasmModule,
    ConnectOptions as WasmConnectOptions,
    RegisterOptions as WasmRegisterOptions,
    MessageOptions as WasmMessageOptions,
    CompressionHint
} from './InternalServiceWasmClient.js';

// Export all types
export * from './types/index.js';

// Export type-safe discriminated union narrowing helpers
export { isResponseType, isRequestType, isVariant } from './type-guards.js';
export type { DiscriminatorOf, ResponseType, RequestType } from './type-guards.js';

// Re-export as default for convenience
export { InternalServiceWasmClient as default } from './InternalServiceWasmClient.js';
