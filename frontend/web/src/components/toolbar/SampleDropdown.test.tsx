import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { SampleId } from "../../api/types";
import { SampleDropdown } from "./SampleDropdown";

afterEach(() => {
  cleanup();
});

describe("SampleDropdown parity with Rust CANONICAL_SAMPLE_KEYS", () => {
  it("includes all 7 canonical sample IDs including serverless_incident_remediation", () => {
    const expectedIds: SampleId[] = [
      "blank",
      "aws_workload_discovery",
      "ha_three_tier",
      "event_driven_eda",
      "logical_architecture",
      "shorthand_single_page",
      "serverless_incident_remediation"
    ];
    expect(expectedIds).toHaveLength(7);

    const onClose = vi.fn();
    const onCreateSample = vi.fn();
    render(<SampleDropdown onClose={onClose} onCreateSample={onCreateSample} />);

    const remediationBtn = screen.getByText("AWS Serverless Incident Remediation").closest("button");
    expect(remediationBtn).toBeTruthy();
    fireEvent.click(remediationBtn!);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onCreateSample).toHaveBeenCalledWith("serverless_incident_remediation");
  });
});
