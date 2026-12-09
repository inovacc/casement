import { describe, expect, it } from "vitest";
import { parseSchedule, SCHEDULE_USAGE } from "./schedule";

describe("parseSchedule", () => {
  it("lists with no words or with list", () => {
    expect(parseSchedule("")).toEqual({ verb: "list" });
    expect(parseSchedule("  LIST ")).toEqual({ verb: "list" });
  });

  it("reads every <minutes> @<app> <command> and lower-cases the app and the command", () => {
    expect(parseSchedule("every 30 @Instagram collect-at-start")).toEqual({
      verb: "every",
      minutes: 30,
      application: "instagram",
      command: "collect-at-start",
    });
    expect(parseSchedule("every 5   @a   two   words")).toEqual({ verb: "every", minutes: 5, application: "a", command: "two words" });
  });

  it("holds minutes to 5..=10080 and refuses them at the edge and one past it", () => {
    expect(parseSchedule("every 5 @a c")).toMatchObject({ minutes: 5 });
    expect(parseSchedule("every 10080 @a c")).toMatchObject({ minutes: 10080 });
    for (const bad of ["0", "4", "10081", "999999999999999"]) expect(parseSchedule(`every ${bad} @a c`)).toMatch(/^Minutes must be from 5 to 10080/);
    for (const bad of ["-5", "5.5", "1e3", "abc", "+30", "9999999999999999999"]) expect(parseSchedule(`every ${bad} @a c`)).toBe(`Use ${SCHEDULE_USAGE}`);
  });

  it("reads at-start @<app> <command>", () => {
    expect(parseSchedule("at-start @instagram collect-at-start")).toEqual({
      verb: "at-start",
      application: "instagram",
      command: "collect-at-start",
    });
  });

  it("reads on, off and remove with a row number only", () => {
    expect(parseSchedule("off 2")).toEqual({ verb: "off", id: 2 });
    expect(parseSchedule("ON 1")).toEqual({ verb: "on", id: 1 });
    expect(parseSchedule("remove 12")).toEqual({ verb: "remove", id: 12 });
    for (const bad of ["off", "off x", "off -1", "off 1 2", "remove 1.5"]) expect(parseSchedule(bad)).toBe(`Use ${SCHEDULE_USAGE}`);
  });

  it("answers the usage for a missing app, a missing command and an unknown verb", () => {
    for (const bad of ["every 30", "every 30 instagram collect", "every 30 @instagram", "at-start", "at-start @instagram", "dance"]) {
      expect(parseSchedule(bad)).toBe(`Use ${SCHEDULE_USAGE}`);
    }
  });
});
