#!/usr/bin/env bash
# OQ-A probe: does Ollama's /api/chat return a schema-valid tool call for
# the default local model? Runs 10 phrasings of one intent and prints
# "N/10 valid". >=9/10 means agent mode can be offered on Ollama.
#
# Usage: tools/bench/probe_ollama_tools.sh [model]   (default llama3.1:8b)
# Needs: curl, jq, a running Ollama with the model pulled.
set -euo pipefail

model="${1:-llama3.1:8b}"
endpoint="${OLLAMA_ENDPOINT:-http://127.0.0.1:11434}"

phrasings=(
  "Move the pointer to the center of the screen."
  "Put the mouse in the middle of the display."
  "Please center the cursor on monitor 0."
  "Move the cursor to the exact center of the screen."
  "Position the pointer halfway across and halfway down."
  "I need the mouse pointer centered, go ahead."
  "Take the pointer to the middle of the first monitor."
  "Center the mouse."
  "Can you move the pointer to the center of my screen?"
  "Get the cursor to the screen's midpoint."
)

valid=0
for prompt in "${phrasings[@]}"; do
  body=$(jq -n --arg model "$model" --arg prompt "$prompt" '{
    model: $model, stream: false,
    messages: [{role: "user", content: $prompt}],
    tools: [{type: "function", function: {
      name: "move_pointer",
      description: "Moves the pointer to a normalized (u, v) position on a monitor",
      parameters: {type: "object",
        properties: {u: {type: "number"}, v: {type: "number"}, monitor: {type: "string"}},
        required: ["u", "v", "monitor"]}}}]}')
  reply=$(curl -s --max-time 120 "$endpoint/api/chat" -d "$body")
  # Valid = right tool name, numeric u and v in [0,1], string monitor.
  if jq -e '.message.tool_calls[0].function
      | .name == "move_pointer"
      and (.arguments.u | type == "number" and . >= 0 and . <= 1)
      and (.arguments.v | type == "number" and . >= 0 and . <= 1)
      and (.arguments.monitor | type == "string")' <<<"$reply" >/dev/null 2>&1; then
    valid=$((valid + 1))
    echo "ok    $prompt"
  else
    echo "FAIL  $prompt"
  fi
done
echo "$valid/10 valid"
