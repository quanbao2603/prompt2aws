import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { EXAMPLE_ITEMS, SampleDropdown } from "./SampleDropdown";

afterEach(() => cleanup());

describe("SampleDropdown Templates Gallery", () => {
  it("renders all 50 AWS templates (10 per category), removes subtitle/auto-reset copy, and filters by category & level", () => {
    const onClose = vi.fn();
    const onCreateSample = vi.fn();
    const { container } = render(<SampleDropdown onClose={onClose} onCreateSample={onCreateSample} />);

    expect(screen.getByRole("dialog", { name: "Templates" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /\+ New Blank Canvas/i })).toBeTruthy();
    expect(screen.queryByText(/start from a pre-built diagram/i)).toBeNull();
    expect(screen.queryByText(/Auto-reset on reload/i)).toBeNull();
    expect(EXAMPLE_ITEMS).toHaveLength(50);
    expect(container.querySelectorAll(".p2a-tpl-card")).toHaveLength(50);
    expect(screen.getByRole("button", { name: /3-Tier HA Web App \(ALB \+ ECS \+ RDS\)/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /AWS Workload \(VPC \+ ALB \+ ECS \+ RDS\)/i })).toBeTruthy();

    // Filter by Data & AI category (10 templates)
    fireEvent.click(screen.getByRole("button", { name: "Data & AI" }));
    expect(container.querySelectorAll(".p2a-tpl-card")).toHaveLength(10);

    // Filter by Advanced (★★★) level inside Data & AI -> 4 templates
    fireEvent.click(screen.getByRole("button", { name: "Advanced templates" }));
    expect(container.querySelectorAll(".p2a-tpl-card")).toHaveLength(4);

    // Switch to Beginner level + Web & App -> 3 templates
    fireEvent.click(screen.getByRole("button", { name: "Web & App" }));
    fireEvent.click(screen.getByRole("button", { name: "Beginner templates" }));
    expect(container.querySelectorAll(".p2a-tpl-card")).toHaveLength(3);
    expect(screen.queryByRole("button", { name: /3-Tier HA Web App/i })).toBeNull();
  });

  it("renders primary AWS mini icons (up to 4 + extra count) from listSamples + iconLoader", async () => {
    const onClose = vi.fn();
    const onCreateSample = vi.fn();
    const listSamples = vi.fn().mockResolvedValue([
      {
        id: "aws_bedrock_rag_genai",
        title: "Amazon Bedrock RAG Chat",
        subtitle: "Cognito + Lambda + Bedrock + OpenSearch RAG.",
        category: "Data & AI",
        level: 3,
        node_count: 9,
        edge_count: 9,
        primary_icons: [
          { slug: "amazon-cloudfront", label: "CloudFront", asset: "icons/services/networking-content-delivery/amazon-cloudfront.svg" },
          { slug: "amazon-cognito", label: "Cognito", asset: "icons/services/security-identity/amazon-cognito.svg" },
          { slug: "amazon-api-gateway", label: "API Gateway", asset: "icons/services/networking-content-delivery/amazon-api-gateway.svg" },
          { slug: "aws-lambda", label: "Lambda", asset: "icons/services/compute/aws-lambda.svg" },
          { slug: "amazon-bedrock", label: "Bedrock", asset: "icons/services/artificial-intelligence/amazon-bedrock.svg" }
        ]
      }
    ]);
    const iconLoader = {
      fetchIconDataUrl: vi.fn(async (asset: string) => `data:image/svg+xml;utf8,${asset}`)
    };

    render(
      <SampleDropdown
        onClose={onClose}
        onCreateSample={onCreateSample}
        iconLoader={iconLoader}
        listSamples={listSamples}
      />
    );

    fireEvent.click(screen.getByRole("button", { name: "Data & AI" }));
    expect(await screen.findByAltText("CloudFront")).toBeTruthy();
    expect(screen.getByAltText("Cognito")).toBeTruthy();
    expect(screen.getByAltText("API Gateway")).toBeTruthy();
    expect(screen.getByAltText("Lambda")).toBeTruthy();
    expect(screen.queryByAltText("Bedrock")).toBeNull(); // capped at 4 primary icons
    expect(screen.getByText("+5")).toBeTruthy(); // 9 nodes - 4 shown
    expect(screen.getByText("9n · 9e")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Amazon Bedrock RAG Chat/i }));
    expect(onCreateSample).toHaveBeenCalledWith("aws_bedrock_rag_genai");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("invokes onCreateSample and onClose when selecting blank canvas, close, or backdrop", () => {
    const onClose = vi.fn();
    const onCreateSample = vi.fn();
    const { container } = render(
      <SampleDropdown onClose={onClose} onCreateSample={onCreateSample} />
    );

    fireEvent.click(screen.getByRole("button", { name: /\+ New Blank Canvas/i }));
    expect(onCreateSample).toHaveBeenCalledWith("blank");
    expect(onClose).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Close templates" }));
    expect(onClose).toHaveBeenCalledTimes(2);

    const backdrop = container.querySelector(".p2a-backdrop") as HTMLElement;
    fireEvent.click(backdrop);
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});
