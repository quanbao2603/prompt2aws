/**
 * Reactive theme hook listening to `matchMedia('(prefers-color-scheme: dark)')`
 * when mode is `"system"` and syncing `data-theme="light" | "dark"` on the root element.
 */

import { useEffect, useState } from "react";

import type { ResolvedTheme, ThemePreset } from "../api/types";

const DARK_MEDIA_QUERY = "(prefers-color-scheme: dark)";

function detectSystemTheme(): ResolvedTheme {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return "dark";
  }
  return window.matchMedia(DARK_MEDIA_QUERY).matches ? "dark" : "light";
}

export function useTheme(initialTheme: ThemePreset = "system") {
  const [theme, setTheme] = useState<ThemePreset>(initialTheme);
  const [systemTheme, setSystemTheme] = useState<ResolvedTheme>(detectSystemTheme);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return undefined;
    }
    const mql = window.matchMedia(DARK_MEDIA_QUERY);
    setSystemTheme(mql.matches ? "dark" : "light");

    const onChange = (event: MediaQueryListEvent) => {
      setSystemTheme(event.matches ? "dark" : "light");
    };

    if (typeof mql.addEventListener === "function") {
      mql.addEventListener("change", onChange);
      return () => mql.removeEventListener("change", onChange);
    }
    if (typeof mql.addListener === "function") {
      mql.addListener(onChange);
      return () => mql.removeListener(onChange);
    }
    return undefined;
  }, []);

  const resolvedTheme: ResolvedTheme = theme === "system" ? systemTheme : theme;

  useEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.dataset.theme = resolvedTheme;
    }
  }, [resolvedTheme]);

  return { theme, resolvedTheme, setTheme };
}
