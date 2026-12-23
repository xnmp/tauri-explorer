/** Settings search, shared by both Settings menus: every word of the query must
 *  start a word (or punctuation mark) somewhere in `terms`. */
export function matchesSettingsQuery(query: string, ...terms: string[]): boolean {
  const text = terms.join(" ").toLowerCase();
  const wordStarts = [...text.matchAll(/[\p{L}\p{N}]+|[^\p{L}\p{N}\s]/gu)].map((word) => word.index);
  return query.toLowerCase().split(/\s+/).filter(Boolean)
    .every((token) => wordStarts.some((start) => text.startsWith(token, start)));
}
