// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CustomApiSettings } from "./CustomApiSettings";
import { defaultCustomApi } from "../types/customApi";

afterEach(cleanup);

describe("custom API settings", () => {
  it("preserves header row order while renaming a header", () => {
    const config = { ...defaultCustomApi(), headers: { "X-One": "first", "X-Two": "second" } };
    const change = vi.fn();
    render(<CustomApiSettings config={config} onChange={change} />);
    fireEvent.change(screen.getByLabelText("Header 1 name"), { target: { value: "X-First" } });
    expect(Object.keys(change.mock.lastCall?.[0].headers)).toEqual(["X-First", "X-Two"]);
  });

  it("adding a header does not overwrite an existing row after deletions", () => {
    const config = { ...defaultCustomApi(), headers: { "X-Header-1": "one", "X-Header-3": "three" } };
    const change = vi.fn();
    render(<CustomApiSettings config={config} onChange={change} />);
    fireEvent.click(screen.getByRole("button", { name: "Add header" }));
    expect(change.mock.lastCall?.[0].headers["X-Header-3"]).toBe("three");
    expect(Object.keys(change.mock.lastCall?.[0].headers)).toHaveLength(3);
  });

  it("offers Gemini Interactions and Z.ai presets without any stored credential", () => {
    const change = vi.fn();
    render(<CustomApiSettings onChange={change} />);
    fireEvent.click(screen.getByRole("button", { name: "Gemini AI Studio" }));
    expect(change).toHaveBeenLastCalledWith(expect.objectContaining({
      endpoint: "https://generativelanguage.googleapis.com/v1beta/interactions",
      format: "gemini_interactions", auth_header: "x-goog-api-key", auth_prefix: "", tools: true,
      disclosure_acknowledged: false,
    }));
    fireEvent.click(screen.getByRole("button", { name: "Z.ai" }));
    expect(change).toHaveBeenLastCalledWith(expect.objectContaining({
      endpoint: "https://api.z.ai/api/paas/v4/chat/completions", format: "open_ai", vision: false,
      headers: { "Accept-Language": "en-US,en" },
    }));
  });

  it("exposes generic request and response mappings and no credential textarea", () => {
    render(<CustomApiSettings onChange={vi.fn()} />);
    expect(screen.getByLabelText("Request JSON template")).toBeTruthy();
    expect(screen.getByLabelText("Response text pointer")).toBeTruthy();
    expect(screen.queryByLabelText("Stored API key")).toBeNull();
  });

  it("clears destination consent when the endpoint changes", () => {
    const change = vi.fn();
    render(<CustomApiSettings onChange={change} />);
    fireEvent.change(screen.getByLabelText("Full endpoint URL"), { target: { value: "https://example.com/infer" } });
    expect(change).toHaveBeenLastCalledWith(expect.objectContaining({
      endpoint: "https://example.com/infer", disclosure_endpoint: "", disclosure_acknowledged: false,
    }));
  });
});
