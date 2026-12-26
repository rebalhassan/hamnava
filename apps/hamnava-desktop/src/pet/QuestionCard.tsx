import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
export interface QuestionCardProps {
  actionId: string;
  question: string;
  onAnswer: (actionId: string, answer: string) => Promise<void>;
}
export function QuestionCard({ actionId, question, onAnswer }: QuestionCardProps) {
  const [answer, setAnswer] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return <form className="flex flex-col gap-2" aria-label="Hamnava asks" onSubmit={(event) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true); setError(null);
    void onAnswer(actionId, answer).catch(() => { setError("The answer could not be sent. Try again."); setBusy(false); });
  }}>
    <p className="text-[14px] font-semibold">{question}</p>
    <div className="flex gap-2">
      <Input autoFocus aria-label="Your answer" value={answer} maxLength={1000} disabled={busy} onChange={(event) => setAnswer(event.target.value)} />
      <Button type="submit" disabled={busy}>Answer</Button>
    </div>
    {error && <p role="alert" className="text-[13px] text-destructive">{error}</p>}
  </form>;
}
