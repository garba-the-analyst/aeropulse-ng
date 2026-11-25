import { describe, expect, it } from "vitest";
import { filterCommands, type Command } from "./CommandPalette";

const mk = (id: string, label: string, group: string, hint?: string): Command => ({
  id,
  label,
  group,
  hint,
  run: () => undefined,
});

const cmds = [
  mk("r50", "Range 50 km", "Display"),
  mk("r280", "Range 280 km", "Display"),
  mk("src-sim", "Source: Simulator", "Data source", "coded default"),
  mk("tour", "Start guided walkthrough", "Help"),
];

describe("filterCommands", () => {
  it("returns everything for an empty query", () => {
    expect(filterCommands(cmds, "  ")).toHaveLength(4);
  });
  it("matches case-insensitively on label", () => {
    expect(filterCommands(cmds, "RANGE").map((c) => c.id)).toEqual(["r50", "r280"]);
  });
  it("requires every term to match (AND)", () => {
    expect(filterCommands(cmds, "range 280").map((c) => c.id)).toEqual(["r280"]);
  });
  it("searches group and hint text", () => {
    expect(filterCommands(cmds, "coded").map((c) => c.id)).toEqual(["src-sim"]);
    expect(filterCommands(cmds, "help").map((c) => c.id)).toEqual(["tour"]);
  });
  it("returns nothing when no command matches", () => {
    expect(filterCommands(cmds, "zzz")).toEqual([]);
  });
});
