import { useCallback, useRef, useSyncExternalStore } from "react";

/**
 * A tiny external store for the overlay. State is a single immutable object;
 * `set` replaces it and schedules one notification per animation frame so a
 * burst of streaming deltas re-renders once, like the old rAF-batched renderer.
 */
export interface Store<T> {
  get(): T;
  set(updater: (state: T) => T): void;
  /** Replace the state without notifying (used for imperative DOM sync). */
  peek(): T;
  subscribe(listener: () => void): () => void;
}

export function createStore<T>(initial: T): Store<T> {
  let state = initial;
  const listeners = new Set<() => void>();
  let frame: number | null = null;

  const flush = () => {
    frame = null;
    for (const listener of listeners) listener();
  };

  return {
    get: () => state,
    peek: () => state,
    set(updater) {
      const next = updater(state);
      if (Object.is(next, state)) return;
      state = next;
      if (frame === null) {
        frame = requestAnimationFrame(flush);
      }
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

/**
 * Select a slice of a store, re-rendering only when the selected value changes
 * by `Object.is`. Selectors should return primitives or stable references.
 */
export function useStore<T, S>(store: Store<T>, selector: (state: T) => S): S {
  const selectorRef = useRef(selector);
  selectorRef.current = selector;
  const lastState = useRef<T | undefined>(undefined);
  const lastSelected = useRef<S | undefined>(undefined);

  const getSnapshot = useCallback(() => {
    const state = store.get();
    if (lastState.current === state) return lastSelected.current as S;
    const selected = selectorRef.current(state);
    lastState.current = state;
    lastSelected.current = selected;
    return selected;
  }, [store]);

  return useSyncExternalStore(store.subscribe, getSnapshot, getSnapshot);
}
