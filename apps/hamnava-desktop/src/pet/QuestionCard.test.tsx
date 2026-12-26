// @vitest-environment jsdom
import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { QuestionCard } from "./QuestionCard";
it("submits the typed answer with the question's action id", () => {
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  render(<QuestionCard actionId="a1" question="Which file?" onAnswer={onAnswer} />);
  fireEvent.change(screen.getByRole("textbox", { name: "Your answer" }), { target: { value: "notes.txt" } });
  fireEvent.click(screen.getByRole("button", { name: "Answer" }));
  expect(onAnswer).toHaveBeenCalledWith("a1", "notes.txt");
});
