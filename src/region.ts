/** The number and date habits set in Windows, which Excel follows too. */

const parts = new Intl.NumberFormat(undefined, { useGrouping: true }).formatToParts(1234567.5);
const part = (type: string, usual: string) => parts.find((p) => p.type === type)?.value ?? usual;
const order = new Intl.DateTimeFormat().formatToParts(new Date(2024, 2, 14)).map((p) => p.type);

export const decimal = part("decimal", ".");
export const group = part("group", ",");
export const dayFirst = order.indexOf("day") < order.indexOf("month");
/** With a decimal comma, formulas separate arguments with semicolons. */
export const listSep = decimal === "," ? ";" : ",";
export const country = new Intl.Locale(new Intl.NumberFormat().resolvedOptions().locale).maximize().region;

/** Reads a number as it is displayed. */
export const toNumber = (s: string) => Number(s.replaceAll(group, "").replace(decimal, "."));
