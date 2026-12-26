import { expect, it } from "vitest";
import { describeError } from "./telemetry";

it("reports the error type and bundle position, never the message", () => {
  const error = new TypeError("Cannot use 'in' operator to search for 'x' in my secret text");
  error.stack = [
    `TypeError: ${error.message}`,
    "    at Panel (http://tauri.localhost/assets/index-Ab12.js:40:1234)",
    "    at http://localhost:1420/src/windows/Panel.tsx?t=1766:12:5",
  ].join("\n");
  const described = describeError(error);
  expect(described).toEqual({
    name: "TypeError",
    frames: ["index-Ab12.js:40:1234", "Panel.tsx:12:5"],
  });
  expect(JSON.stringify(described)).not.toContain("secret");
});

it("drops rejected values that are not errors", () => {
  expect(describeError("could not open C:\\Users\\Jane\\notes.txt")).toEqual({
    name: "NonError.string",
    frames: [],
  });
  expect(describeError({ Forbidden: { label: "secret" } }).name).toBe("NonError.Forbidden");
  expect(describeError({ code: "audio", message: "secret" }).name).toBe("NonError.audio");
});
