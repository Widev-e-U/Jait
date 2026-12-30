import { PrimaryLink, type PrimaryLinkStatusEvent } from "./services/primary-link.js";

export { getStateDirectory } from "./state-directory.js";

/** CLI entry point. This loads only the outbound runtime and starts no HTTP server. */
export function prepareNode({
  gateway,
  nodeName,
  quiet,
  onStatus,
}: {
  gateway: string;
  nodeName?: string;
  quiet?: boolean;
  onStatus?: (event: PrimaryLinkStatusEvent) => void;
}) {
  const link = new PrimaryLink({ primaryGateway: gateway, nodeName, requirePairing: true, quiet, onStatus });
  return {
    nodeId: link.nodeId,
    hasCredential: link.hasStoredCredential(),
    terminalChatCredential: () => link.storedCredential(),
    start: (token?: string) => link.startPaired(token),
    setTerminalChatProjectRoot: (projectRoot?: string) => link.setTerminalChatProjectRoot(projectRoot),
    setTerminalChatProjectRoots: (roots: readonly string[]) => link.setTerminalChatProjectRoots(roots),
    stop: () => link.stop(),
  };
}
