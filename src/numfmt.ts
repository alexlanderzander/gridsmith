/** Adds or removes one decimal place in a number format, in every section. */
export function changeDecimals(fmt: string, by: 1 | -1, shown: string): string {
  if (/^general$/i.test(fmt)) {
    const have = /[.,](\d+)$/.exec(shown)?.[1].length ?? 0;
    const n = Math.max(0, have + by);
    return n ? `0.${"0".repeat(n)}` : "0";
  }
  if (fmt === "@") return fmt;
  return fmt
    .split(";")
    .map((section) => {
      const m = /[0#?](\.([0#?]+))?(?!.*[0#?])/.exec(section);
      if (!m) return section;
      const have = m[2]?.length ?? 0;
      const n = Math.min(30, Math.max(0, have + by));
      const end = m.index + 1;
      return section.slice(0, end) + (n ? `.${"0".repeat(n)}` : "") + section.slice(end + (m[1]?.length ?? 0));
    })
    .join(";");
}
