import { Check, Copy, ExternalLink, KeyRound, LogIn, TriangleAlert } from "lucide-react";
import { useState } from "react";

import { copyToClipboard } from "../lib/bridge";
import { cn } from "../lib/cn";
import type { SignInInfo } from "../lib/types";
import { cancelSignIn, openSettings, openUrl, startSignIn } from "../state/overlay";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";

/*
 * The signed-out card: a centred device-login panel. Layout follows the
 * 21st.dev "Enable 2FA Card" / "One Time Password Sign In Card" patterns
 * (icon badge, numbered steps, code shown in separate cells), restyled with
 * the FinalClues tokens.
 */

function failureText(info: SignInInfo): string {
  if (info.phase === "denied") return "The sign-in was denied on the website.";
  if (info.phase === "expired") return "The code expired before it was approved.";
  if (info.phase === "cancelled") return "Sign-in cancelled.";
  return info.error || "Sign-in failed.";
}

function Badge({ icon: Icon, tone = "brand" }: { icon: typeof LogIn; tone?: "brand" | "warning" }) {
  return (
    <div
      className={cn(
        "mx-auto flex size-14 items-center justify-center rounded-full ring-8",
        tone === "brand"
          ? "bg-brand-lime text-brand-lime-ink ring-brand-lime/25"
          : "bg-warning/15 text-warning ring-warning/10",
      )}
    >
      <Icon size={22} strokeWidth={1.75} aria-hidden="true" />
    </div>
  );
}

function CodeCells({ code }: { code: string }): React.ReactElement {
  const [copied, setCopied] = useState(false);
  const groups = code.split("-");
  return (
    <div className="flex items-center justify-center gap-2">
      <div
        className="flex items-center gap-1 select-text"
        aria-label={`Sign-in code ${code}`}
        role="group"
      >
        {groups.map((group, gi) => (
          <div key={gi} className="flex items-center gap-1">
            {gi > 0 && <span className="px-0.5 text-muted-foreground" aria-hidden="true">–</span>}
            {[...group].map((ch, ci) => (
              <span
                key={ci}
                className="flex h-9 w-7 items-center justify-center rounded-lg border border-border bg-background text-lg font-medium text-foreground tabular-nums shadow-xs"
              >
                {ch}
              </span>
            ))}
          </div>
        ))}
      </div>
      <button
        type="button"
        aria-label="Copy the sign-in code"
        className="inline-flex size-9 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/6 hover:text-foreground"
        onClick={() => {
          void copyToClipboard(code).then((ok) => {
            if (!ok) return;
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1200);
          });
        }}
      >
        {copied ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}
      </button>
    </div>
  );
}

function Step({
  n,
  title,
  children,
  done = false,
}: {
  n: number;
  title: string;
  children?: React.ReactNode;
  done?: boolean;
}): React.ReactElement {
  return (
    <li className="relative flex gap-3 pb-4 last:pb-0">
      <span
        className={cn(
          "relative z-10 flex size-6 shrink-0 items-center justify-center rounded-full text-xs tabular-nums",
          done ? "bg-brand-lime text-brand-lime-ink" : "bg-muted text-muted-foreground",
        )}
      >
        {done ? <Check size={12} aria-hidden="true" /> : n}
      </span>
      <div className="min-w-0 flex-1 pt-0.5">
        <p className="text-sm font-medium text-foreground">{title}</p>
        {children && <div className="mt-2">{children}</div>}
      </div>
    </li>
  );
}

export function SignInPanel({ info }: { info?: SignInInfo }): React.ReactElement {
  const shell =
    "card mx-auto w-full max-w-sm rounded-2xl border border-border bg-card p-6 text-center shadow-sm";

  // Not started yet: the welcome state.
  if (!info) {
    return (
      <div data-kind="signed-out" className={shell}>
        <Badge icon={LogIn} />
        <h2 className="mt-5 font-heading text-xl font-medium tracking-tight text-foreground">
          Sign in to FinalClues
        </h2>
        <p className="mt-1.5 text-sm text-muted-foreground">
          We open finalclues.com in your browser and you approve this Mac with a short code.
        </p>
        <div className="mt-5 flex flex-col gap-2">
          <Button variant="primary" className="w-full justify-center" onClick={startSignIn}>
            Sign in with your browser
          </Button>
          <Button variant="ghost" className="w-full justify-center" onClick={() => openSettings()}>
            Open settings
          </Button>
        </div>
      </div>
    );
  }

  const failed = ["denied", "expired", "cancelled", "error"].includes(info.phase);
  if (failed) {
    return (
      <div data-kind="signed-out" className={shell}>
        <Badge icon={TriangleAlert} tone="warning" />
        <h2 className="mt-5 font-heading text-xl font-medium tracking-tight text-foreground">
          Sign-in didn't finish
        </h2>
        <p className="mt-1.5 text-sm text-muted-foreground">{failureText(info)}</p>
        <div className="mt-5 flex flex-col gap-2">
          <Button variant="primary" className="w-full justify-center" onClick={startSignIn}>
            Try again
          </Button>
          <Button variant="ghost" className="w-full justify-center" onClick={cancelSignIn}>
            Dismiss
          </Button>
        </div>
      </div>
    );
  }

  if (info.phase === "starting" || !info.userCode) {
    return (
      <div data-kind="signed-out" className={shell}>
        <Badge icon={KeyRound} />
        <h2 className="mt-5 font-heading text-xl font-medium tracking-tight text-foreground">
          Getting your code
        </h2>
        <div className="mt-4 flex items-center justify-center gap-2 text-sm text-muted-foreground">
          <Spinner /> Requesting a sign-in code…
        </div>
        <Button variant="ghost" className="mt-4 w-full justify-center" onClick={cancelSignIn}>
          Cancel
        </Button>
      </div>
    );
  }

  const link = info.verificationUriComplete || info.verificationUri;
  return (
    <div data-kind="signed-out" className={shell}>
      <Badge icon={KeyRound} />
      <h2 className="mt-5 font-heading text-xl font-medium tracking-tight text-foreground">
        Approve this Mac
      </h2>
      <p className="mt-1.5 text-sm text-muted-foreground">
        Three quick steps. This window updates by itself.
      </p>

      <ol className="mt-5 text-left">
        <Step n={1} title="Open the sign-in page" done={false}>
          <Button
            variant="primary"
            className="w-full justify-center"
            disabled={!link}
            onClick={() => {
              if (link) openUrl(link);
            }}
          >
            <ExternalLink size={14} aria-hidden="true" /> Open finalclues.com
          </Button>
        </Step>
        <Step n={2} title="Check the code matches">
          <CodeCells code={info.userCode} />
        </Step>
        <Step n={3} title="Approve, then come back">
          <p className="flex items-center gap-2 text-sm text-muted-foreground" aria-live="polite">
            <Spinner />
            {info.phase === "slow-down" ? "Still waiting for approval…" : "Waiting for approval…"}
          </p>
        </Step>
      </ol>

      <Button variant="ghost" className="mt-4 w-full justify-center" onClick={cancelSignIn}>
        Cancel
      </Button>
    </div>
  );
}
