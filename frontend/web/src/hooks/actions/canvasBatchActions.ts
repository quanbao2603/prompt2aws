/**
 * Batch semantic reparenting actions (`W-P1-2`).
 */

import type { NodeReparentMove } from "../../canvas/viewportInteraction";
import { makeTopologyPatch } from "../../canvas/patches/topologyPatchBuilder";
import { execTopologyMutation, type MutationExecCtx } from "./canvasMutationActions";
import type { LatestDocSnapshot } from "../document/useWorkspaceDocs";

export async function execReparentNodesBatch(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  moves: NodeReparentMove[]
) {
  if (!cur.docId || !cur.doc || moves.length === 0) return;
  const single = moves.length === 1 ? moves[0] : null;
  const label = single ? `Move ${single.id} ${single.parent ? `into ${single.parent}` : "to root"}` : `Reparent ${moves.length} nodes`;
  const payload = makeTopologyPatch(
    cur.pageId, cur.revision, cur.topoFp, label, `web-reparent-${Date.now()}`,
    moves.map((m) => ({ op: "move_node_parent", id: m.id, parent: m.parent }))
  );
  await execTopologyMutation(ctx, cur, {
    payload,
    successMsg: single
      ? `Moved "${single.id}" ${single.parent ? `into "${single.parent}"` : "to root"}.`
      : `Moved ${moves.length} nodes.`
  });
}
