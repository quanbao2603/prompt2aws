import { useCallback, useEffect, useState } from "react";

import type { WorkspaceIacFileEntry } from "../../../api/types";
import { entryPath, sortWorkspaceIacFiles } from "./driftHelpers";

export interface UseDriftWorkspaceFilesResult {
  workspaceFiles: WorkspaceIacFileEntry[];
  selectedPath: string;
  setSelectedPath: (p: string) => void;
}

export function useDriftWorkspaceFiles(
  listWorkspaceIacFiles: () => Promise<WorkspaceIacFileEntry[]>,
  docId: string
): UseDriftWorkspaceFilesResult {
  const [workspaceFiles, setWorkspaceFiles] = useState<WorkspaceIacFileEntry[]>([]);
  const [selectedPath, setSelectedPath] = useState("");

  useEffect(() => {
    if (!docId) return undefined;
    let active = true;
    void listWorkspaceIacFiles().then(
      (files) => {
        if (!active) return;
        const sorted = sortWorkspaceIacFiles(files);
        setWorkspaceFiles(sorted);
        const first = sorted[0] ? entryPath(sorted[0]) : "";
        if (first) setSelectedPath((p) => p || first);
      },
      () => active && setWorkspaceFiles([])
    );
    return () => { active = false; };
  }, [listWorkspaceIacFiles, docId]);

  const updateSelectedPath = useCallback((p: string) => setSelectedPath(p), []);

  return { workspaceFiles, selectedPath, setSelectedPath: updateSelectedPath };
}
