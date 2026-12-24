import React, { useEffect, useMemo } from "react";

import type {
  ByokTestResult,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../../api/types";
import { AiModelsSidebar } from "./AiModelsSidebar";
import { pickNextVisibleModelKey, resolveModelSelection } from "./providerPresets";

export interface AiModelsModalProps {
  open: boolean;
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  busy?: boolean;
  onSelectModelKey: (key: string) => void;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onDeleteModel: (id: string) => Promise<void>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
  onClose: () => void;
}

export const AiModelsModal: React.FC<AiModelsModalProps> = ({
  open,
  sessionModels,
  selectedModelKey,
  busy = false,
  onSelectModelKey,
  onSaveModel,
  onDeleteModel,
  onTestModel,
  onClose
}) => {
  useEffect(() => {
    if (!open) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  const resolvedModel = useMemo(
    () => resolveModelSelection(selectedModelKey, sessionModels),
    [selectedModelKey, sessionModels]
  );

  const handleDeleteModel = async (id: string) => {
    await onDeleteModel(id);
    if (selectedModelKey === `profile:${id}`) {
      const remaining = sessionModels.filter((m) => m.id !== id);
      onSelectModelKey(pickNextVisibleModelKey(remaining));
    }
  };

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="AI Models & API Keys"
      data-testid="ai-models-modal"
      onClick={onClose}
      className="p2a-backdrop"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="p2a-panel p2a-sh flex max-h-[86vh] w-full max-w-4xl flex-col overflow-hidden rounded-xl border"
      >
        <AiModelsSidebar
          layout="modal"
          sessionModels={sessionModels}
          selectedModelKey={resolvedModel?.key ?? ""}
          busy={busy}
          onSelectModelKey={onSelectModelKey}
          onSaveModel={onSaveModel}
          onDeleteModel={handleDeleteModel}
          onTestModel={onTestModel}
          onClose={onClose}
        />
      </div>
    </div>
  );
};

export default AiModelsModal;
