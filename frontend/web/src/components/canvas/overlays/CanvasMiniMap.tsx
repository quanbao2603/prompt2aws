import React from "react";
import { MiniMap, type Node as RfNode } from "@xyflow/react";

const MINIMAP_STYLE: React.CSSProperties = { marginRight: 44 };
const minimapNodeColor = (n: RfNode) => (n.type === "awsContainer" ? "#cbd5e1" : "#FF9900");

export const CanvasMiniMap: React.FC<{ maskColor: string }> = ({ maskColor }) => (
  <MiniMap
    position="bottom-right"
    style={MINIMAP_STYLE}
    pannable
    zoomable
    nodeColor={minimapNodeColor}
    maskColor={maskColor}
  />
);

export default CanvasMiniMap;
