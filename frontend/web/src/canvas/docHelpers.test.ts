import { afterEach, describe, expect, it } from "vitest";

import {
  buildRouteUrl,
  parseWorkbenchTab,
  readDeepLinkFromLocation,
  readDocIdFromHash,
  readPageIdFromHash,
  readProposalIdFromHash,
  readTabFromLocation,
  writeDocIdToHash,
  writeRouteToLocation
} from "./docHelpers";

describe("docHelpers deep-link parsing and clean SPA routes", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("parses doc, page, tab, home, and proposal from clean path URLs", () => {
    window.history.replaceState(null, "", "/docs/my_arch");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "my_arch",
      pageId: "",
      tab: "canvas",
      home: false,
      proposalId: ""
    });

    window.history.replaceState(null, "", "/docs/my%20arch/findings?page=page_2#proposal=prop_1");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "my arch",
      pageId: "page_2",
      tab: "findings",
      home: false,
      proposalId: "prop_1"
    });
    expect(readTabFromLocation()).toBe("findings");

    window.history.replaceState(null, "", "/home");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "",
      pageId: "",
      tab: "canvas",
      home: true,
      proposalId: ""
    });

    window.history.replaceState(null, "", "/discovery");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "",
      pageId: "",
      tab: "discovery",
      home: false,
      proposalId: ""
    });

    window.history.replaceState(null, "", "/docs/my_arch/not_a_tab");
    expect(readDeepLinkFromLocation().tab).toBe("canvas");
    expect(parseWorkbenchTab("PRICING")).toBe("pricing");
    expect(parseWorkbenchTab("unknown")).toBe("");
  });

  it("keeps backward compatibility for legacy #doc= and ?query= deep links", () => {
    window.history.replaceState(null, "", "/#doc=doc_1&page=page_2&proposal=prop_abc");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "doc_1",
      pageId: "page_2",
      tab: "canvas",
      home: false,
      proposalId: "prop_abc"
    });
    expect(readDocIdFromHash()).toBe("doc_1");
    expect(readPageIdFromHash()).toBe("page_2");
    expect(readProposalIdFromHash()).toBe("prop_abc");

    window.history.replaceState(null, "", "/?doc=doc_q&page=page_q&tab=drift&proposal=prop_q");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "doc_q",
      pageId: "page_q",
      tab: "drift",
      home: false,
      proposalId: "prop_q"
    });

    window.history.replaceState(null, "", "/#proposal=prop_draft");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "",
      pageId: "",
      tab: "canvas",
      home: false,
      proposalId: "prop_draft"
    });
  });

  it("builds and writes clean SPA URLs while preserving pending proposal= unless cleared with null", () => {
    expect(buildRouteUrl({ docId: "my arch", tab: "canvas" })).toBe("/docs/my%20arch");
    expect(buildRouteUrl({ docId: "my_arch", tab: "pricing", pageId: "p2", proposalId: "pr1" })).toBe(
      "/docs/my_arch/pricing?page=p2#proposal=pr1"
    );
    expect(buildRouteUrl({ docId: "", tab: "discovery" })).toBe("/discovery");
    expect(buildRouteUrl({ docId: "", home: true })).toBe("/home");
    expect(buildRouteUrl({ docId: "" })).toBe("/");

    window.history.replaceState(null, "", "/#doc=doc_1&proposal=prop_keep");
    writeDocIdToHash("doc_1", "page_2");
    expect(window.location.pathname).toBe("/docs/doc_1");
    expect(window.location.search).toBe("?page=page_2");
    expect(window.location.hash).toBe("#proposal=prop_keep");

    writeRouteToLocation({ docId: "doc_1", tab: "findings", push: true });
    expect(window.location.pathname).toBe("/docs/doc_1/findings");
    expect(window.location.hash).toBe("#proposal=prop_keep");

    writeDocIdToHash("doc_1", undefined, null);
    expect(window.location.pathname).toBe("/docs/doc_1");
    expect(window.location.search).toBe("");
    expect(window.location.hash).toBe("");
  });
});
