// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { VoiceIndicator } from "./VoiceIndicator";
afterEach(cleanup);
it("announces recording without a keyboard input", () => {
  render(<VoiceIndicator level={0.5} elapsedMs={1000} transcribing={false} />);
  expect(screen.getByRole("status").textContent).toContain("Listening");
  expect(screen.queryByRole("textbox")).toBeNull();
});
it("shows the last five second countdown", () => {
  render(
    <VoiceIndicator level={0.2} elapsedMs={55_000} transcribing={false} />,
  );
  expect(screen.getByRole("status").textContent).toContain("5s left");
});
it("distinguishes stopped-mic local transcription", () => {
  render(<VoiceIndicator level={0} elapsedMs={6000} transcribing />);
  expect(screen.getByRole("status").textContent).toContain("Transcribing");
});
it("places the compact waveform after the status text", () => {
  const { container } = render(<VoiceIndicator level={0.5} elapsedMs={1000} transcribing={false} />);
  const indicator = screen.getByRole("status");
  expect(indicator.firstElementChild?.textContent).toContain("Listening");
  expect(indicator.lastElementChild).toBe(container.querySelector(".voice-wave"));
});
it.each([
  [true, false], [false, true],
])("pulses for transcription or microphone startup (%s, %s)", (transcribing, pending) => {
  const { container } = render(<VoiceIndicator level={0} elapsedMs={0} transcribing={transcribing} pending={pending} />);
  expect(container.querySelector(".voice-wave")?.getAttribute("data-pulsing")).toBe("true");
});
it("uses bounded actual audio levels rather than random animation", () => {
  const { container, rerender } = render(
    <VoiceIndicator level={0} elapsedMs={0} transcribing={false} />,
  );
  const quiet = [
    ...container.querySelectorAll<HTMLElement>(".voice-wave-bar"),
  ].map((bar) => bar.style.transform);
  rerender(<VoiceIndicator level={1} elapsedMs={100} transcribing={false} />);
  const loud = [
    ...container.querySelectorAll<HTMLElement>(".voice-wave-bar"),
  ].map((bar) => bar.style.transform);
  expect(quiet.length).toBe(5);
  expect(loud).not.toEqual(quiet);
  expect(
    container.querySelector(".voice-wave")?.getAttribute("aria-hidden"),
  ).toBe("true");
});
