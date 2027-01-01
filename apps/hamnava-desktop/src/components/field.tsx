import type { JSX, ReactNode } from "react";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";

interface FieldProps {
  label: string;
  htmlFor?: string;
  description?: ReactNode;
  hint?: ReactNode;
  className?: string;
  /** What the setup guide calls this row when the pet points at it. */
  guide?: string;
  children: ReactNode;
}

/** One settings row: the label and short description on the left, the control and any hint on the right. */
export function Field({
  label,
  htmlFor,
  description,
  hint,
  className,
  guide,
  children,
}: FieldProps): JSX.Element {
  return (
    <div
      data-guide={guide}
      className={cn(
        "setting-row grid grid-cols-1 gap-x-8 gap-y-2 bg-card px-4 py-3 sm:grid-cols-[190px_minmax(0,1fr)]",
        className,
      )}
    >
      <div className="space-y-1">
        <Label htmlFor={htmlFor} className="text-[14px] font-bold">
          {label}
        </Label>
        {description && (
          <p className="text-xs leading-5 text-muted-foreground">
            {description}
          </p>
        )}
      </div>
      <div className="min-w-0 space-y-2">
        {children}
        {hint && (
          <p className="text-xs leading-5 text-muted-foreground">{hint}</p>
        )}
      </div>
    </div>
  );
}

interface SectionProps {
  title: string;
  description?: ReactNode;
  headingRef?: React.Ref<HTMLHeadingElement>;
  id?: string;
  children: ReactNode;
}

/** A settings page: the section title, an optional intro, then its fields. */
export function Section({
  title,
  description,
  headingRef,
  id,
  children,
}: SectionProps): JSX.Element {
  return (
    <section aria-labelledby={id} className="max-w-[640px]">
      <h2
        id={id}
        ref={headingRef}
        tabIndex={-1}
        className="text-[24px] leading-8 outline-none"
      >
        {title}
      </h2>
      {description && (
        <p className="mt-1 max-w-[520px] text-[13.5px] leading-5 text-muted-foreground">
          {description}
        </p>
      )}
      <div className="mt-[22px]">{children}</div>
    </section>
  );
}
