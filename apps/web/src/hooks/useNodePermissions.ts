import { useCallback, useEffect, useRef, useState } from "react";
import {
  NODE_CAPABILITIES,
  type NodeCapability,
  type NodeWithPermissions,
} from "@jait/shared";
import { sendGatewayCommand, subscribeGatewayEvents } from "@/lib/gateway-events";

let nextRequestId = 0;

export interface NodePermissionsSnapshot {
  nodes: NodeWithPermissions[];
}

export interface NodePermissionsApi {
  /** Registered nodes with their capability grants (id, name, platform, online, firstSeenAt, permissions). */
  nodes: NodeWithPermissions[];
  /** True until the first snapshot has been received from the gateway. */
  loading: boolean;
  /** Connection/load error, if any. */
  error: string | null;
  /** True while a save is in flight (until the next snapshot arrives). */
  saving: boolean;
  /** Error from the most recent save, if any. */
  saveError: string | null;
  /** Send a fresh `nodes.list` request to the gateway. */
  refresh: () => void;
  /** Send `nodes.update-permissions` for a node. Resolved by the gateway after applying the change. */
  updatePermissions: (nodeId: string, grants: Partial<Record<NodeCapability, boolean>>) => void;
  /** Forget a disconnected node and its stored permission grants. */
  forgetNode: (nodeId: string) => void;
}

export function useNodePermissions(token: string | null): NodePermissionsApi {
  const [nodes, setNodes] = useState<NodeWithPermissions[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const pendingSave = useRef<{ id: string; timeout: ReturnType<typeof setTimeout> } | null>(null);

  const requestList = useCallback(() => {
    sendGatewayCommand(token, { type: "nodes.list" });
  }, [token]);

  const clearSave = useCallback(() => {
    if (pendingSave.current) clearTimeout(pendingSave.current.timeout);
    pendingSave.current = null;
  }, []);

  useEffect(() => {
    if (!token) return;
    setNodes([]);
    setLoading(true);
    setError(null);
    setSaving(false);
    setSaveError(null);
    const unsubscribe = subscribeGatewayEvents([
      "gateway.connected", "gateway.disconnected", "nodes.permissions", "nodes.permissions.saved", "error",
    ], ({ type, payload }) => {
      if (type === "gateway.connected") {
        requestList();
      } else if (type === "gateway.disconnected") {
        setError("Failed to reach the gateway for node permissions.");
        if (pendingSave.current) {
          clearSave();
          setSaving(false);
          setSaveError("The connection closed before the gateway confirmed the change.");
        }
      } else if (type === "nodes.permissions") {
        const snapshot = payload as NodePermissionsSnapshot | undefined;
        if (!Array.isArray(snapshot?.nodes)) return;
        setNodes(snapshot.nodes);
        setLoading(false);
        setError(null);
      } else {
        const reply = payload as { requestId?: string; message?: string } | undefined;
        if (!pendingSave.current || reply?.requestId !== pendingSave.current.id) return;
        clearSave();
        setSaving(false);
        setSaveError(type === "error" ? reply.message ?? "Gateway returned an error." : null);
      }
    });
    requestList();
    return () => { unsubscribe(); clearSave(); };
  }, [clearSave, requestList, token]);

  const save = useCallback((type: "nodes.update-permissions" | "nodes.forget", payload: {
    nodeId: string;
    grants?: Partial<Record<NodeCapability, boolean>>;
  }) => {
    if (pendingSave.current) return;
    const id = `node-permissions-${++nextRequestId}`;
    if (!sendGatewayCommand(token, { type, payload: { ...payload, requestId: id } })) {
      setSaveError("Gateway connection is not open yet. Try again in a moment.");
      return;
    }
    setSaveError(null);
    setSaving(true);
    const timeout = setTimeout(() => {
      pendingSave.current = null;
      setSaving(false);
      setSaveError("The gateway did not confirm the change. Check the current permissions before retrying.");
      requestList();
    }, 10_000);
    pendingSave.current = { id, timeout };
  }, [requestList, token]);

  const updatePermissions = useCallback((nodeId: string, grants: Partial<Record<NodeCapability, boolean>>) => {
    save("nodes.update-permissions", { nodeId, grants });
  }, [save]);

  const forgetNode = useCallback((nodeId: string) => {
    save("nodes.forget", { nodeId });
  }, [save]);

  return {
    nodes,
    loading,
    error,
    saving,
    saveError,
    refresh: requestList,
    updatePermissions,
    forgetNode,
  };
}

export { NODE_CAPABILITIES };
