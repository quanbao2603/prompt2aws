import React from "react";

import type { PricingReport } from "../../../api/types";
import { IcoCheck } from "../../SvgIcon";
import { PositiveNumericTextInput } from "../NumericInput";
import { PRICE_BASIS_LABEL } from "./pricingHelpers";

const CLS_TD = "px-3 py-2";

export interface PricingTableProps {
  report: PricingReport;
  skuHints: Record<string, string[]>;
  drafts: Record<string, { sku?: string; quantity?: string }>;
  busy: boolean;
  canPersistNode: boolean;
  onDraftChange: (nodeId: string, cell: { sku?: string; quantity?: string }) => void;
  onSaveNode: (nodeId: string) => void;
}

export const PricingTable: React.FC<PricingTableProps> = ({
  report,
  skuHints,
  drafts,
  busy,
  canPersistNode,
  onDraftChange,
  onSaveNode
}) => {
  const unknownSet = new Set(report.unknown_sku_node_ids ?? []);

  return (
    <div className="p2a-card overflow-x-auto rounded-xl border">
      <table className="w-full text-left text-xs">
        <thead className="border-b p2a-bdr p2a-bg-ch p2a-sub">
          <tr>
            {["Node", "Service", "Source", "SKU (What-If)", "Qty"].map((h) => (
              <th key={h} className={CLS_TD}>
                {h}
              </th>
            ))}
            <th className={`${CLS_TD} text-right`}>Est / mo</th>
            <th className={CLS_TD}>Formula / Assumption</th>
            <th className={`${CLS_TD} text-right`}>Persist</th>
          </tr>
        </thead>
        <tbody className="text-xs">
          {report.line_items.map((item) => {
            const draft = drafts[item.node_id];
            const skuVal = draft?.sku ?? item.sku ?? "";
            const qtyVal = draft?.quantity ?? (item.quantity != null ? String(item.quantity) : "1");
            const isUnknown = Boolean(item.unknown_sku || unknownSet.has(item.node_id));
            const key = item.service_key.toLowerCase();
            const hintList = skuHints[item.service_key] ?? Object.entries(skuHints).find(([k]) => key.includes(k))?.[1] ?? [];
            const listId = hintList.length > 0 ? `sku-${item.node_id}` : undefined;
            const basis = item.price_basis ? PRICE_BASIS_LABEL[item.price_basis] ?? item.price_basis : null;
            const formula = item.formula_breakdown || item.assumption;
            return (
              <tr key={item.node_id} className="border-t p2a-bdr-s p2a-hov">
                <td className={`${CLS_TD} font-medium`}>{item.label}</td>
                <td className={`${CLS_TD} font-mono p2a-sub`}>{item.service_key}</td>
                <td className={CLS_TD}>
                  {basis ? (
                    <span data-testid={`pricing-basis-${item.node_id}`} className="rounded border px-1.5 py-0.5 p2a-xs">
                      {basis}
                    </span>
                  ) : null}
                </td>
                <td className="px-3 py-1.5">
                  <input
                    list={listId}
                    aria-label={`SKU for ${item.node_id}`}
                    data-testid={`pricing-sku-${item.node_id}`}
                    value={skuVal}
                    placeholder={hintList[0] ?? "default"}
                    onChange={(e) => onDraftChange(item.node_id, { ...draft, sku: e.target.value })}
                    className="p2a-input w-28 rounded border px-1.5 py-0.5 font-mono p2a-sm"
                  />
                  {listId ? (
                    <datalist id={listId}>
                      {hintList.map((h) => (
                        <option key={h} value={h} />
                      ))}
                    </datalist>
                  ) : null}
                </td>
                <td className="px-3 py-1.5">
                  <PositiveNumericTextInput
                    ariaLabel={`Quantity for ${item.node_id}`}
                    testId={`pricing-qty-${item.node_id}`}
                    allowDecimal
                    value={qtyVal}
                    onChange={(next) => onDraftChange(item.node_id, { ...draft, quantity: next })}
                    className="p2a-input w-16 rounded border px-1.5 py-0.5 text-right font-mono p2a-sm"
                  />
                </td>
                <td className={`${CLS_TD} text-right font-mono font-semibold`}>
                  {isUnknown ? (
                    <span data-testid={`pricing-unknown-badge-${item.node_id}`} className="p2a-badge-danger rounded border px-1.5 py-0.5 p2a-xs">
                      Unknown SKU
                    </span>
                  ) : (
                    `$${item.monthly_usd_est.toFixed(2)}`
                  )}
                </td>
                <td className={`${CLS_TD} p2a-muted`}>{formula}</td>
                <td className="px-3 py-1.5 text-right">
                  {canPersistNode ? (
                    <button
                      type="button"
                      data-testid={`pricing-save-${item.node_id}`}
                      disabled={busy || !draft}
                      onClick={() => onSaveNode(item.node_id)}
                      className="p2a-btn-card p2a-xs"
                    >
                      <IcoCheck className="h-3 w-3" /> Save
                    </button>
                  ) : null}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
};
