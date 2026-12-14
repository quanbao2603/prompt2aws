import { afterEach, describe, expect, it } from "vitest";

import {
  readDeepLinkFromLocation,
  readDocIdFromHash,
  readPageIdFromHash,
  readProposalIdFromHash,
  writeDocIdToHash
} from "./docHelpers";

describe("docHelpers deep-link parsing and hash preservation (W-P0-1)", () => {
  afterEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("parses doc, page, and proposal from #hash and falls back to ?query", () => {
    window.history.replaceState(null, "", "/#doc=doc_1&page=page_2&proposal=prop_abc");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "doc_1",
      pageId: "page_2",
      proposalId: "prop_abc"
    });
    expect(readDocIdFromHash()).toBe("doc_1");
    expect(readPageIdFromHash()).toBe("page_2");
    expect(readProposalIdFromHash()).toBe("prop_abc");

    window.history.replaceState(null, "", "/?doc=doc_q&page=page_q&proposal=prop_q");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "doc_q",
      pageId: "page_q",
      proposalId: "prop_q"
    });

    window.history.replaceState(null, "", "/#proposal=prop_draft");
    expect(readDeepLinkFromLocation()).toEqual({
      docId: "",
      pageId: "",
      proposalId: "prop_draft"
    });
  });

  it("preserves pending proposal= across writeDocIdToHash unless explicitly cleared with null", () => {
    window.history.replaceState(null, "", "/#doc=doc_1&proposal=prop_keep");
    writeDocIdToHash("doc_1", "page_2");
    expect(window.location.hash).toBe("#doc=doc_1&page=page_2&proposal=prop_keep");

    writeDocIdToHash("doc_1", undefined, null);
    expect(window.location.hash).toBe("#doc=doc_1");
  });
});
