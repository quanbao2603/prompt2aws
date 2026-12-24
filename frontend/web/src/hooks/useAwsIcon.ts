/**
 * Shared deduped AWS SVG icon hook replacing 3 duplicated icon-fetching effects.
 * Relies on `IconLoaderPort` RAM LRU cache + in-flight promise deduplication.
 */

import { useEffect, useState } from "react";

import type { IconLoaderPort } from "../api/client";

export function useAwsIcon(
  iconLoader: IconLoaderPort | null,
  assetPath?: string | null,
  revision = 0
): string | null {
  const [url, setUrl] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    if (!iconLoader || !assetPath) {
      setUrl(null);
      return undefined;
    }
    void iconLoader.fetchIconDataUrl(assetPath).then((resolved) => {
      if (active) setUrl(resolved);
    });
    return () => {
      active = false;
    };
  }, [iconLoader, assetPath, revision]);

  return url;
}
