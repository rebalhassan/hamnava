// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ModelSelector } from "./ModelSelector";

afterEach(cleanup);
beforeEach(() => vi.clearAllMocks());

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

const baseProps = {
  value: "",
  sourceKey: "ollama:http://127.0.0.1:11434:0",
  onSelect: vi.fn(),
  onVerify: vi.fn(async () => undefined),
  onFetch: vi.fn(async () => ["qwen3-vl:8b", "gemma3:4b"]),
};

it("keeps both controls disabled until provider setup is ready", () => {
  render(<ModelSelector {...baseProps} ready={false} />);

  expect((screen.getByLabelText("Model") as HTMLSelectElement).disabled).toBe(true);
  expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(true);
  expect(baseProps.onFetch).not.toHaveBeenCalled();
});

it("does not auto-verify an already-configured model when a list is fetched", async () => {
  const onVerify = vi.fn(async () => undefined);
  render(<ModelSelector {...baseProps} value="gemma3:4b" ready onVerify={onVerify} />);
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "gemma3:4b" });

  expect((screen.getByLabelText("Model") as HTMLSelectElement).value).toBe("gemma3:4b");
  expect(onVerify).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "gemma3:4b" } });
  expect(onVerify).toHaveBeenCalledWith("gemma3:4b");
});

it("shows the saved model before any fetch, so a save or reopen never blanks it", () => {
  render(<ModelSelector {...baseProps} value="gpt-6.1-terra" ready />);
  const select = screen.getByLabelText("Model") as HTMLSelectElement;
  expect(select.value).toBe("gpt-6.1-terra");
  expect(screen.getByRole("option", { name: "gpt-6.1-terra" })).toBeTruthy();
  expect(baseProps.onFetch).not.toHaveBeenCalled();
});

it("enables selection only after a successful fetch", async () => {
  render(<ModelSelector {...baseProps} ready />);
  const select = screen.getByLabelText("Model") as HTMLSelectElement;
  const fetchButton = screen.getByRole("button", { name: "Fetch models" });

  expect(select.disabled).toBe(true);
  expect((fetchButton as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(fetchButton);
  expect(await screen.findByRole("option", { name: "gemma3:4b" })).toBeTruthy();
  expect((screen.getByLabelText("Model") as HTMLSelectElement).disabled).toBe(false);
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "qwen3-vl:8b" } });
  expect(baseProps.onVerify).toHaveBeenCalledWith("qwen3-vl:8b");
  await waitFor(() => expect(baseProps.onSelect).toHaveBeenCalledWith("qwen3-vl:8b"));
});

it("does not commit a model while its image probe is pending", async () => {
  const pending = deferred<void>();
  const onVerify = vi.fn(() => pending.promise);
  const onSelect = vi.fn();
  render(<ModelSelector {...baseProps} ready onVerify={onVerify} onSelect={onSelect} />);
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "gemma3:4b" });
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "gemma3:4b" } });

  expect(screen.getByRole("status").textContent).toMatch(/checking/i);
  expect(onSelect).not.toHaveBeenCalled();
  await act(async () => pending.resolve());
  await waitFor(() => expect(onSelect).toHaveBeenCalledWith("gemma3:4b"));
});

it("keeps unsupported and unverified models out of the committed config", async () => {
  const onVerify = vi
    .fn<() => Promise<void>>()
    .mockRejectedValueOnce(new Error("This model does not support image input."))
    .mockRejectedValueOnce(new Error("The provider is rate limiting the request."));
  const onSelect = vi.fn();
  render(<ModelSelector {...baseProps} ready onVerify={onVerify} onSelect={onSelect} />);
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "gemma3:4b" });
  const select = screen.getByLabelText("Model");

  fireEvent.change(select, { target: { value: "gemma3:4b" } });
  expect((await screen.findByRole("alert")).textContent).toMatch(/does not support image input/i);
  fireEvent.change(select, { target: { value: "qwen3-vl:8b" } });
  expect((await screen.findByRole("alert")).textContent).toMatch(/couldn.t verify/i);
  expect(onSelect).not.toHaveBeenCalled();
});

it("shows the native curated probe failure without selecting the model", async () => {
  const onSelect = vi.fn();
  const onVerify = vi.fn(async () => {
    throw { InvalidInput: "The image check request was rejected (HTTP 400). Check the provider endpoint and model." };
  });
  render(<ModelSelector {...baseProps} ready onVerify={onVerify} onSelect={onSelect} />);
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "gemma3:4b" });
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "gemma3:4b" } });

  expect((await screen.findByRole("alert")).textContent).toContain("HTTP 400");
  expect(onSelect).not.toHaveBeenCalled();
});

it("allows retrying an unverified image check for the same model", async () => {
  const onVerify = vi.fn<() => Promise<void>>()
    .mockRejectedValueOnce(new Error("The provider is rate limiting the request."))
    .mockResolvedValueOnce(undefined);
  const onSelect = vi.fn();
  render(<ModelSelector {...baseProps} ready onVerify={onVerify} onSelect={onSelect} />);
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "qwen3-vl:8b" });
  const select = screen.getByLabelText("Model");

  fireEvent.change(select, { target: { value: "qwen3-vl:8b" } });
  expect((await screen.findByRole("alert")).textContent).toMatch(/couldn.t verify/i);
  fireEvent.change(select, { target: { value: "qwen3-vl:8b" } });

  await waitFor(() => expect(onSelect).toHaveBeenCalledWith("qwen3-vl:8b"));
  expect(onVerify).toHaveBeenCalledTimes(2);
});

it("discards a late probe result after the provider context changes", async () => {
  const pending = deferred<void>();
  const onVerify = vi.fn(() => pending.promise);
  const onSelect = vi.fn();
  const { rerender } = render(
    <ModelSelector {...baseProps} ready onVerify={onVerify} onSelect={onSelect} />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  await screen.findByRole("option", { name: "gemma3:4b" });
  fireEvent.change(screen.getByLabelText("Model"), { target: { value: "gemma3:4b" } });
  rerender(
    <ModelSelector
      {...baseProps}
      ready
      onVerify={onVerify}
      onSelect={onSelect}
      sourceKey="open_ai_compat:https://other.example/v1:1"
    />,
  );
  await act(async () => pending.resolve());

  expect(onSelect).not.toHaveBeenCalled();
  expect(screen.queryByText(/verified/i)).toBeNull();
});

it("explains the synthetic image check and possible provider charge", () => {
  render(<ModelSelector {...baseProps} ready />);

  expect(screen.getByText(/synthetic 32×32 image/i)).toBeTruthy();
  expect(screen.getByText(/provider may charge/i)).toBeTruthy();
});

it("shows loading and a curated retryable error without exposing rejection details", async () => {
  const pending = deferred<string[]>();
  const onFetch = vi.fn(() => pending.promise);
  render(<ModelSelector {...baseProps} ready onFetch={onFetch} />);
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));

  expect(screen.getByRole("button", { name: "Fetching…" })).toBeTruthy();
  await act(async () => pending.reject(new Error("private key in provider response")));

  expect(screen.getByRole("alert").textContent).toMatch(/couldn.t fetch models/i);
  expect(screen.queryByText(/private key in provider response/)).toBeNull();
  expect((screen.getByRole("button", { name: "Fetch models" }) as HTMLButtonElement).disabled).toBe(false);
});

it("changing_endpoint_discards_stale_fetch_results", async () => {
  const pending = deferred<string[]>();
  const onFetch = vi.fn(() => pending.promise);
  const { rerender } = render(
    <ModelSelector {...baseProps} ready onFetch={onFetch} sourceKey="ollama:127.0.0.1:11434:0" />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Fetch models" }));
  rerender(
    <ModelSelector {...baseProps} ready onFetch={onFetch} sourceKey="ollama:127.0.0.1:11435:0" />,
  );

  await act(async () => pending.resolve(["stale-model"]));

  expect(screen.queryByRole("option", { name: "stale-model" })).toBeNull();
  expect((screen.getByLabelText("Model") as HTMLSelectElement).disabled).toBe(true);
});
