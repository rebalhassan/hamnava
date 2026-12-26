// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SpeechIndicator } from "./SpeechIndicator";
afterEach(cleanup);
it("idle reserves no geometry", () => { const { container } = render(<SpeechIndicator phase="idle" onStop={vi.fn()} />); expect(container.childElementCount).toBe(0); });
it("keyboard Stop cannot submit or close its parent", () => { const stop = vi.fn(), parent = vi.fn(); render(<div onKeyDown={parent}><SpeechIndicator phase="speaking" onStop={stop} /></div>); fireEvent.keyDown(screen.getByRole("button", { name: "Stop speech" }), { key: "Enter" }); expect(stop).toHaveBeenCalledTimes(1); expect(parent).not.toHaveBeenCalled(); expect(screen.getByRole("status").textContent).toContain("Speaking"); });
