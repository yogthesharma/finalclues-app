import { motion, useReducedMotion } from "motion/react";

import { useOverlay } from "../state/overlay";
import { BrandMark } from "./BrandMark";
import { SignInPanel } from "./SignInPanel";

/**
 * The whole signed-out window: a centred sign-in screen and nothing else. No
 * meetings list, no sidebar, no call prompt — just the brand, one line and the
 * existing device-code sign-in flow.
 */
export function SignedOutScreen(): React.ReactElement {
  const info = useOverlay((s) => s.overlay.signIn);
  const reduced = useReducedMotion();

  return (
    <motion.div
      data-kind="signed-out"
      initial={reduced ? false : { opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      transition={reduced ? { duration: 0 } : { duration: 0.2, ease: "easeOut" }}
      className="signed-out-screen flex min-h-[280px] flex-1 flex-col items-center justify-center gap-5 py-10"
    >
      <div className="flex flex-col items-center gap-3 text-center">
        <span className="text-primary">
          <BrandMark className="h-9 w-11" />
        </span>
        <h1 className="font-heading text-xl leading-tight font-medium text-foreground">
          Sign in to start using FinalClues
        </h1>
        <p className="max-w-[42ch] text-sm text-muted-foreground">
          We open finalclues.com in your browser and you approve this Mac with a short code.
        </p>
      </div>
      <SignInPanel info={info} />
    </motion.div>
  );
}
