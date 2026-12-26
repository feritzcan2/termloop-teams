import { useEffect, useState } from "react";

// Only store IDs or internal routes. Resolve labels against the current snapshot.
export function useMenuHistory(name: string, current?: string | null) {
  const key = "termloop-teams.menu." + name;
  const [items, setItems] = useState<string[]>(() => {
    try {
      const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
      if (Array.isArray(value)) return value.filter(item => typeof item === "string");
    } catch { /* Private browsing may disable storage. */ }
    return [];
  });
  useEffect(() => {
    if (current) setItems(previous => [current, ...previous.filter(item => item !== current)].slice(0, 5));
  }, [current]);
  useEffect(() => {
    try { localStorage.setItem(key, JSON.stringify(items)); } catch { /* Keep the in-memory list. */ }
  }, [items, key]);
  return [items, setItems] as const;
}
