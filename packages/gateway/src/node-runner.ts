import { PrimaryLink } from "./services/primary-link.js";

export { getStateDirectory } from "./state-directory.js";

/** CLI entry point. This loads only the outbound runtime and starts no HTTP server. */
export function prepareNode({ gateway, nodeName }: { gateway: string; nodeName?: string }) {
  const link = new PrimaryLink({ primaryGateway: gateway, nodeName, requirePairing: true });
  return {
    nodeId: link.nodeId,
    hasCredential: link.hasStoredCredential(),
    start: (token?: string) => link.startPaired(token),
    stop: () => link.stop(),
  };
}
