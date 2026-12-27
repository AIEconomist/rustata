import { afterEach, describe, expect, it, vi } from "vitest";

import { maybeInEurope } from "./region";

describe("maybeInEurope", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it.each([
    "Europe/Berlin",
    "Europe/London",
    "Atlantic/Canary",
    "Arctic/Longyearbyen",
    // In the EU or under French law, but named after another continent or ocean.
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
    // Old names and clocks that say nothing about the place.
    "GB",
    "UTC",
    "Etc/GMT-1",
    "",
  ])("counts %j", (zone) => {
    expect(maybeInEurope(zone)).toBe(true);
  });

  it.each([
    "America/New_York",
    "America/Argentina/Buenos_Aires",
    "US/Pacific",
    "Canada/Eastern",
    "Africa/Lagos",
    "Asia/Kolkata",
    "Australia/Sydney",
    "Indian/Maldives",
    "Pacific/Auckland",
  ])("doesn't count %j", (zone) => {
    expect(maybeInEurope(zone)).toBe(false);
  });

  it("reads the clock's zone, and counts a clock without one", () => {
    const clock = vi.spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions");
    const zoneIs = (timeZone: string | undefined) =>
      clock.mockReturnValue({ timeZone } as Intl.ResolvedDateTimeFormatOptions);
    zoneIs("America/New_York");
    expect(maybeInEurope()).toBe(false);
    zoneIs("Europe/Paris");
    expect(maybeInEurope()).toBe(true);
    zoneIs(undefined);
    expect(maybeInEurope()).toBe(true);
    clock.mockImplementation(() => {
      throw new Error("Intl is blocked");
    });
    expect(maybeInEurope()).toBe(true);
  });
});
