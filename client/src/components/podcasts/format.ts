export const BACKLOG_OPTIONS = [
  { value: "0", label: "None" },
  { value: "1", label: "Newest 1" },
  { value: "5", label: "Newest 5" },
  { value: "all", label: "All" },
] as const;

export type BacklogValue = (typeof BACKLOG_OPTIONS)[number]["value"];

/** Show Notes and descriptions are feed HTML: keep the text, drop the markup. DOMParser runs no scripts. */
export function htmlToText(html: string): string {
  const withBreaks = html.replace(/<br\s*\/?>|<\/(p|div|li)>/gi, "\n");
  const doc = new DOMParser().parseFromString(withBreaks, "text/html");
  // Script and style text is not part of the notes.
  doc.body.querySelectorAll("script, style").forEach((node) => node.remove());
  return (doc.body.textContent ?? "").replace(/\n{3,}/g, "\n\n").trim();
}

export function formatPodcastDate(iso: string | null): string | null {
  if (!iso) return null;
  return new Date(iso).toLocaleDateString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
}
