import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ExportDropdown } from "./ExportDropdown";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("ExportDropdown direct .drawio.xml options (P1-2)", () => {
  it("current-page Draw.io XML item calls onExport with drawio.xml filename override", () => {
    const onExport = vi.fn();
    const onClose = vi.fn();
    render(<ExportDropdown pageCount={1} onClose={onClose} onExport={onExport} />);

    fireEvent.click(screen.getByRole("button", { name: "Download Draw.io XML (.drawio.xml)" }));

    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onExport).toHaveBeenCalledWith("drawio", undefined, "drawio.xml");
  });

  it("all-pages Draw.io XML item exports drawio_multipage with drawio.xml override", () => {
    const onExport = vi.fn();
    render(<ExportDropdown pageCount={2} onClose={vi.fn()} onExport={onExport} />);

    fireEvent.click(screen.getByRole("button", { name: "Draw.io XML (All Pages)" }));

    expect(onExport).toHaveBeenCalledWith("drawio_multipage", undefined, "drawio.xml");
  });

  it("plain Draw.io item keeps the default extension (no override)", () => {
    const onExport = vi.fn();
    render(<ExportDropdown pageCount={1} onClose={vi.fn()} onExport={onExport} />);

    fireEvent.click(screen.getByRole("button", { name: "Download Draw.io (.drawio)" }));

    expect(onExport).toHaveBeenCalledWith("drawio", undefined);
  });

  it("offers PDF single-page + all-pages export and Architecture Spec generator", () => {
    const onExport = vi.fn();
    const onOpenArchitectureSpec = vi.fn();
    render(
      <ExportDropdown
        pageCount={2}
        onClose={vi.fn()}
        onExport={onExport}
        onOpenArchitectureSpec={onOpenArchitectureSpec}
      />
    );

    fireEvent.click(screen.getByRole("button", { name: "Download PDF (.pdf)" }));
    expect(onExport).toHaveBeenCalledWith("pdf", 2.0);

    fireEvent.click(screen.getByRole("button", { name: "PDF (All Pages)" }));
    expect(onExport).toHaveBeenCalledWith("pdf_multipage", 2.0);

    fireEvent.click(screen.getByTestId("export-architecture-spec-btn"));
    expect(onOpenArchitectureSpec).toHaveBeenCalledTimes(1);
  });
});
