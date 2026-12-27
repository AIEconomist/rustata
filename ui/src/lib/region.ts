// The website applies the same rule; change both together.

/** Zones outside Europe where the same rules hold: parts of the EU, and France's other territories. */
const EUROPE_ELSEWHERE = new Set([
  "Africa/Ceuta",
  "America/Cayenne",
  "America/Guadeloupe",
  "America/Marigot",
  "America/Martinique",
  "America/Miquelon",
  "America/St_Barthelemy",
  "Asia/Famagusta",
  "Asia/Nicosia",
  "Indian/Kerguelen",
  "Indian/Mayotte",
  "Indian/Reunion",
  "Pacific/Gambier",
  "Pacific/Marquesas",
  "Pacific/Noumea",
  "Pacific/Tahiti",
  "Pacific/Wallis",
]);

/**
 * The clock's time zone. It says where someone is without looking up their IP address. It is
 * unknown where an extension or a hardened browser blocks `Intl`.
 */
function clockZone(): string | undefined {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone;
  } catch {
    return undefined;
  }
}

/**
 * Whether someone may be in the EU or the UK, where the rules want a yes before a site keeps an ID
 * in their browser for statistics. Every zone counts that isn't named after another continent or
 * ocean, such as those in Europe, the Atlantic and the Arctic, and so does an unknown one.
 */
export function maybeInEurope(zone: string | undefined = clockZone()): boolean {
  if (!zone || EUROPE_ELSEWHERE.has(zone)) return true;
  return !/^(Africa|America|Asia|Australia|Canada|Indian|Pacific|US)\//.test(zone);
}
