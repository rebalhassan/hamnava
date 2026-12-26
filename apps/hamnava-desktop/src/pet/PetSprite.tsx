import { useState, type JSX } from "react";
import type { DragHandlers } from "./usePetDrag";
import { PET_POSES, type PetPose } from "./petPose";

/** A fixed draggable viewport over the sheet, with idle-art fallback. */
export function PetSprite({ handlers, pose = "idle" }: { handlers: DragHandlers; pose?: PetPose }): JSX.Element {
  const [source, setSource] = useState<"sheet" | "idle" | "missing">("sheet");
  return (
    <div
      className={`pet-sprite${source === "missing" ? " pet-sprite-placeholder" : ""}`}
      style={{ overflow: "hidden" }}
      {...handlers}
    >
      {source !== "missing" && (
        <img
          key={source}
          src={source === "sheet" ? "/pet/states.png" : "/pet/idle.png"}
          alt=""
          draggable={false}
          style={{
            display: "block",
            maxWidth: "none",
            width: source === "sheet" ? `${PET_POSES.length * 100}%` : "100%",
            height: "100%",
            pointerEvents: "none",
            transform: source === "sheet" ? `translateX(${-PET_POSES.indexOf(pose) * (100 / PET_POSES.length)}%)` : undefined,
          }}
          onError={() => setSource(source === "sheet" ? "idle" : "missing")}
        />
      )}
    </div>
  );
}
