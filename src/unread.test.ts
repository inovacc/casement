import { describe, expect, it } from "vitest";
import { badgeLabel, badgeSpeech } from "./unread";

describe("the unread badge of a tab", () => {
  it("shows nothing for zero and for what is not a count", () => {
    for (const bad of [0, -1, 0.5, NaN, Infinity, -Infinity]) expect(badgeLabel(bad)).toBe("");
  });

  it("shows the number up to 99 and 99+ above", () => {
    expect(badgeLabel(1)).toBe("1");
    expect(badgeLabel(99)).toBe("99");
    expect(badgeLabel(100)).toBe("99+");
    expect(badgeLabel(4294967295)).toBe("99+");
  });

  it("says the label with unread, or nothing", () => {
    expect(badgeSpeech(3)).toBe("3 unread");
    expect(badgeSpeech(120)).toBe("99+ unread");
    expect(badgeSpeech(0)).toBe("");
  });
});
