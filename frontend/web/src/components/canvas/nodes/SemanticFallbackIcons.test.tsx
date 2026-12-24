import { cleanup, render, waitFor } from "@testing-library/react";
import { ReactFlowProvider } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { IconLoaderPort } from "../../../api/client";
import { classifyFallbackIcon } from "../../SvgIcon";
import { AwsServiceNode } from "./AwsServiceNode";
import { CanvasInteractionContext, DEFAULT_CANVAS_INTERACTION } from "../canvasContext";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const baseNodeProps = {
  type: "awsService" as const,
  positionAbsoluteX: 40,
  positionAbsoluteY: 40,
  zIndex: 100,
  isConnectable: true,
  dragging: false,
  selectable: true,
  deletable: true,
  draggable: true,
  selected: false
};

describe("Semantic Fallback Icons in AwsServiceNode", () => {
  it("classifies repository/code, actor/human/caller/reviewer, and generic nodes with safe precedence", () => {
    expect(
      classifyFallbackIcon("external_system", "external_system", "GitHub Repository", "Branch + Pull Request")
    ).toBe("code");
    expect(
      classifyFallbackIcon("external_system", "external_system", "GitHub", "Source & Pull Requests")
    ).toBe("code");
    expect(classifyFallbackIcon("external_system", "gitlab", "GitLab CI")).toBe("code");
    expect(classifyFallbackIcon("external_system", "terraform", "Terraform State")).toBe("code");
    expect(classifyFallbackIcon("external_system", "bitbucket", "Bitbucket Repo")).toBe("code");
    expect(classifyFallbackIcon("external_system", "external_system", "Source Code")).toBe("code");

    expect(
      classifyFallbackIcon("actor", "actor", "Test Caller", "Developer / script")
    ).toBe("user");
    expect(classifyFallbackIcon("actor", "actor", "Human Reviewer")).toBe("user");
    expect(classifyFallbackIcon("external_system", "external_system", "Human Reviewer")).toBe("user");
    expect(classifyFallbackIcon("external_system", "external_system", "Code Reviewer")).toBe("user");
    expect(classifyFallbackIcon("external_system", "operator_console", "Ops Operator")).toBe("user");
    expect(classifyFallbackIcon("external_system", "external_system", "Admin Portal")).toBe("user");
    expect(classifyFallbackIcon("external_system", "external_system", "Mobile Client")).toBe("user");
    expect(classifyFallbackIcon("actor", "users", "Users")).toBe("user");

    // Generic external systems and word-boundary non-matches stay on server fallback.
    expect(
      classifyFallbackIcon("external_system", "external_system", "Payment Gateway", "Stripe REST API")
    ).toBe("server");
    expect(classifyFallbackIcon("external_system", "external_system", "Error Report")).toBe("server");
    expect(classifyFallbackIcon("external_system", "external_system", "Digital Twin")).toBe("server");
    expect(classifyFallbackIcon("external_system", "external_system", "Unicode Codec")).toBe("server");
    expect(classifyFallbackIcon("aws_service", "aws-client-vpn", "AWS Client VPN")).toBe("server");
  });

  it("renders distinct IcoCode, IcoUser, and IcoServer SVGs across icon & card modes and prefers official AWS SVG when loaded", async () => {
    const { container } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <AwsServiceNode
            {...baseNodeProps}
            id="gh_repo"
            data={{
              kind: "external_system",
              label: "GitHub Repository",
              subtitle: "Branch + Pull Request",
              slug: "external_system",
              pinned: false,
              bottleneck: false,
              bodyRect: { x: 40, y: 40, w: 64, h: 64 },
              labelRect: { x: 20, y: 112, w: 104, h: 32 },
              labelLines: ["GitHub Repository"],
              width: 64,
              height: 64
            }}
          />
          <AwsServiceNode
            {...baseNodeProps}
            id="test_caller"
            data={{
              kind: "actor",
              label: "Test Caller",
              subtitle: "Developer / script",
              slug: "actor",
              pinned: false,
              bottleneck: false,
              bodyRect: { x: 160, y: 40, w: 64, h: 64 },
              labelRect: { x: 140, y: 112, w: 104, h: 32 },
              labelLines: ["Test Caller"],
              width: 64,
              height: 64
            }}
          />
          <AwsServiceNode
            {...baseNodeProps}
            id="human_reviewer"
            data={{
              kind: "external_system",
              label: "Human Reviewer",
              slug: "external_system",
              pinned: false,
              bottleneck: false,
              bodyRect: { x: 280, y: 40, w: 168, h: 72 },
              labelRect: { x: 0, y: 0, w: 0, h: 0 },
              labelLines: ["Human Reviewer"],
              width: 168,
              height: 72
            }}
          />
          <AwsServiceNode
            {...baseNodeProps}
            id="partner_api"
            data={{
              kind: "external_system",
              label: "Partner API",
              slug: "external_system",
              pinned: false,
              bottleneck: false,
              bodyRect: { x: 480, y: 40, w: 64, h: 64 },
              labelRect: { x: 460, y: 112, w: 104, h: 32 },
              labelLines: ["Partner API"],
              width: 64,
              height: 64
            }}
          />
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );

    const codeBox = container.querySelector("[data-fallback-icon='code']");
    expect(codeBox).toBeTruthy();
    expect(codeBox?.className).toContain("p2a-card");
    expect(codeBox?.querySelector("path")?.getAttribute("d")).toContain("M5.5 4.5");

    const userBoxes = container.querySelectorAll("[data-fallback-icon='user']");
    expect(userBoxes).toHaveLength(2);
    expect(userBoxes[0]?.className).toContain("p2a-card");
    expect(userBoxes[1]?.className).toContain("p2a-bg-s");
    expect(userBoxes[0]?.querySelector("path")?.getAttribute("d")).toContain("M8 7a2.5");
    expect(userBoxes[1]?.querySelector("path")?.getAttribute("d")).toContain("M8 7a2.5");

    const serverBox = container.querySelector("[data-fallback-icon='server']");
    expect(serverBox).toBeTruthy();
    expect(serverBox?.className).toContain("p2a-card");
    expect(serverBox?.querySelector("path")?.getAttribute("d")).toContain("M2.5 3h11v4");

    // When an official catalog SVG icon loads, it replaces the fallback icon.
    const iconLoader: IconLoaderPort = {
      fetchIconDataUrl: vi.fn().mockResolvedValue("data:image/svg+xml,<svg/>")
    };
    const { container: loadedContainer } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light", iconLoader }}>
            <AwsServiceNode
              {...baseNodeProps}
              id="users_official"
              data={{
                kind: "actor",
                label: "Users",
                slug: "users",
                iconAsset: "icons/resources/general-icons/users.svg",
                pinned: false,
                bottleneck: false,
                labelLines: ["Users"],
                width: 64,
                height: 64
              }}
            />
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );

    await waitFor(() => {
      expect(loadedContainer.querySelector("img[data-aws-icon='official']")).toBeTruthy();
    });
    expect(loadedContainer.querySelector("[data-fallback-icon]")).toBeNull();
  });
});
