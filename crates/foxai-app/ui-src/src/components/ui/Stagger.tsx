import { motion, useReducedMotion, type Variants } from "motion/react";
import type { ReactNode } from "react";

/**
 * A list whose items fade and rise in one after another (30ms apart). The
 * variants propagate from `Stagger` to its `StaggerItem` children, so a page's
 * rows arrive in a gentle cascade instead of all at once.
 */
export function Stagger({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}): React.ReactElement {
  const reduced = useReducedMotion();
  const variants: Variants = {
    hidden: {},
    show: { transition: { staggerChildren: reduced ? 0 : 0.03 } },
  };
  return (
    <motion.div
      className={className}
      variants={variants}
      initial="hidden"
      animate="show"
    >
      {children}
    </motion.div>
  );
}

export function StaggerItem({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}): React.ReactElement {
  const reduced = useReducedMotion();
  const variants: Variants = {
    hidden: reduced ? { opacity: 1 } : { opacity: 0, y: 6 },
    show: {
      opacity: 1,
      y: 0,
      transition: reduced ? { duration: 0 } : { duration: 0.18, ease: "easeOut" },
    },
  };
  return (
    <motion.div className={className} variants={variants}>
      {children}
    </motion.div>
  );
}
