import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { ErrorCode, ERROR_NAMES, errorName } from "../src/errors";

interface ErrorEntry {
  code: number;
  name: string;
  description: string;
  user_message: string;
}

const errors: ErrorEntry[] = JSON.parse(
  readFileSync(resolve(import.meta.dirname, "../../../errors.json"), "utf8"),
);

describe("errors.json parity", () => {
  it("ErrorCode and ERROR_NAMES match errors.json exactly", () => {
    expect(Object.keys(ErrorCode)).toHaveLength(errors.length);
    expect(Object.keys(ERROR_NAMES)).toHaveLength(errors.length);
    for (const entry of errors) {
      expect(
        ErrorCode[entry.name as keyof typeof ErrorCode],
        `ErrorCode.${entry.name}`,
      ).toBe(entry.code);
      expect(errorName(entry.code), `errorName(${entry.code})`).toBe(entry.name);
    }
  });

  it("every name maps back to its own code", () => {
    for (const [name, code] of Object.entries(ErrorCode)) {
      expect(errorName(code), name).toBe(name);
    }
  });
});
