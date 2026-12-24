import React from "react";

type IconProps = { className?: string; style?: React.CSSProperties };

const mk = (d: string): React.FC<IconProps> => ({ className, style }) => (
  <svg
    viewBox="0 0 16 16"
    className={className}
    style={style}
    fill="none"
    stroke="currentColor"
    strokeWidth="1.6"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d={d} />
  </svg>
);

export const IcoPlus = mk("M8 3v10M3 8h10");
export const IcoX = mk("M4 4l8 8M12 4l-8 8");
export const IcoCheck = mk("M3 8.5 6.5 12 13 4.5");
export const IcoUndo = mk("M5 3.5 2 6.5l3 3M2 6.5h7.5a3.5 3.5 0 0 1 0 7H7");
export const IcoFit = mk("M2.5 5.5v-3h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3");
export const IcoMap = mk("M1.5 3.5 5.5 2l5 1.5 4-1.5v10.5l-4 1.5-5-1.5-4 1.5ZM5.5 2v10.5M10.5 3.5V14");
export const IcoPencil = mk("M11 2l3 3-8 8H3v-3l8-8Z");
export const IcoSun = mk("M8 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6ZM8 1v2m0 10v2M1 8h2m10 0h2m-2.1-4.9-1.4 1.4M4.5 11.5l-1.4 1.4m0-9.8 1.4 1.4m7 7 1.4 1.4");
export const IcoMoon = mk("M13.5 9.8A5.5 5.5 0 0 1 6.2 2.5a5.5 5.5 0 1 0 7.3 7.3Z");
export const IcoPulse = mk("M1 8h3l2-5 3 10 2-5h4");
export const IcoEye = mk("M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8s-2.5 4.5-6.5 4.5S1.5 8 1.5 8ZM8 6.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3Z");
export const IcoAlignStart = mk("M2.5 2v12M5 4h8.5v3H5ZM5 9h5.5v3H5Z");
export const IcoAlignCenter = mk("M8 1.5v13M3.5 4h9v3h-9ZM5 9h6v3H5Z");
export const IcoDistributeH = mk("M2.5 2v12M13.5 2v12M6 4.5h4v7H6Z");
export const IcoDistributeV = mk("M2 2.5h12M2 13.5h12M4.5 6h7v4h-7Z");
export const IcoNote = mk("M3 2.5h10v7.5L9.5 13.5H3ZM9.5 10v3.5M5.5 5.5h5M5.5 8h3");
export const IcoCloud = mk("M4.5 12.5h7.5a2.5 2.5 0 0 0 .4-4.96A4 4 0 0 0 4.6 6.2 3 3 0 0 0 4.5 12.5Z");
export const IcoCloudImport = mk("M4.5 11.5h-1a2.5 2.5 0 0 1-.4-4.96A4 4 0 0 1 11 5.5a2.5 2.5 0 0 1 .5 4.9M8 8v5.5M5.8 11.3 8 13.5l2.2-2.2");
export const IcoLock = mk("M3.5 7.5h9v6h-9ZM5.5 7.5V5.5a2.5 2.5 0 0 1 5 0v2");
export const IcoCopy = mk("M5.5 5.5h8v8h-8ZM2.5 10.5V2.5h8");
export const IcoCompare = mk("M4.5 5.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM11.5 13.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM4.5 5.5V12M11.5 10.5V4h-3M11.5 4l-1.5 1.5");
export const IcoCode = mk("M5.5 4.5 2 8l3.5 3.5M10.5 4.5 14 8l-3.5 3.5M9 3l-2 10");
export const IcoHistory = mk("M2.5 8a5.5 5.5 0 1 0 1.4-3.7L2.5 5.8M2.5 2.5v3.3h3.3M8 5v3l2 1.2");
export const IcoRefresh = mk("M13.5 8a5.5 5.5 0 0 1-9.4 3.9L2.5 10.5M2.5 8a5.5 5.5 0 0 1 9.4-3.9L13.5 5.5M13.5 2.5v3h-3M2.5 13.5v-3h3");
export const IcoShield = mk("M8 2 13 4v4c0 3.2-2.1 5.1-5 6-2.9-.9-5-2.8-5-6V4l5-2ZM5.8 8.2 7.3 9.7 10.3 6.5");
export const IcoAlert = mk("M8 2.2 14.5 13.5H1.5ZM8 6.5v3.2M8 11.6h.01");
export const IcoTrash = mk("M2.5 4.5h11M6 4.5V3h4v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5");
export const IcoDownload = mk("M8 2.5v7.5M5 7l3 3 3-3M2.5 11.5v2h11v-2");
export const IcoSearch = mk("M7 11.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9ZM10.2 10.2 13.5 13.5");
export const IcoLayers = mk("M8 2 2 5l6 3 6-3-6-3ZM2 8l6 3 6-3M2 11l6 3 6-3");
export const IcoPanel = mk("M2.5 2.5h4.5v4.5h-4.5ZM9 2.5h4.5v4.5H9ZM2.5 9h4.5v4.5h-4.5ZM9 9h4.5v4.5H9Z");
export const IcoServer = mk("M2.5 3h11v4h-11ZM2.5 9h11v4h-11ZM5 5h.01M5 11h.01");
export const IcoUser = mk("M8 7a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5ZM3 14a5 5 0 0 1 10 0");
export const IcoSliders = mk("M2.5 4h11M2.5 8h11M2.5 12h11M6 2.5v3M10.5 6.5v3M5 10.5v3");
export const IcoChevron = mk("M4 6l4 4 4-4");
export const IcoSparkles = mk("M8 1.5 9.3 5.7 13.5 7 9.3 8.3 8 12.5 6.7 8.3 2.5 7 6.7 5.7ZM13 2v2M14 3h-2M3 11.5v2M4 12.5H2");
export const IcoPlay = mk("M4.5 2.8 13 8l-8.5 5.2Z");
export const IcoAutoLayout = mk(
  "M3 2h3a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1ZM10 9h3a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1h-3a1 1 0 0 1-1-1v-3a1 1 0 0 1 1-1ZM4.5 7v3q0 1.5 1.5 1.5h3"
);
export const IcoLoader = mk("M8 2a6 6 0 1 0 6 6");
export const IcoCompass = mk("M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13ZM10.8 5.2 9.4 9.4 5.2 10.8 6.6 6.6Z");
export const IcoUsers = mk("M6 7.5a2.25 2.25 0 1 0 0-4.5 2.25 2.25 0 0 0 0 4.5ZM1.8 13.5a4.2 4.2 0 0 1 8.4 0M11.2 4.1a2 2 0 0 1 0 3.8M12 10.2a3.3 3.3 0 0 1 2.5 3.3");

export type FallbackIconRole = "code" | "user" | "server";

const REPO_RE = /\b(?:github|gitlab|git|repos?|repository|repositories|bitbucket|terraform|vcs)\b/;
const CODE_RE = /\bcode\b/;
const USER_RE = /\b(?:humans?|reviewers?|users?|callers?|developers?|operators?|admins?|clients?)\b/;
const normTokens = (s?: string | null) => (s ?? "").toLowerCase().replace(/[^a-z0-9]+/g, " ");

export function classifyFallbackIcon(
  kind?: string | null,
  slug?: string | null,
  label?: string | null,
  subtitle?: string | null
): FallbackIconRole {
  const k = (kind ?? "").toLowerCase();
  const s = slug ?? "";
  const isActorKind = k === "actor" || k === "traffic_source";
  if (!isActorKind && /^(aws|amazon)[_-]/i.test(s) && /^(aws_)?service$/.test(k)) {
    return "server";
  }
  const primary = `${normTokens(s)} ${normTokens(label)}`;
  if (REPO_RE.test(primary)) return "code";
  if (isActorKind) return "user";
  const all = `${primary} ${normTokens(subtitle)}`;
  if (USER_RE.test(all)) return "user";
  if (REPO_RE.test(all) || CODE_RE.test(all)) return "code";
  return "server";
}
