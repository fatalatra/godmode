import { useCallback, useLayoutEffect, useRef, useState } from 'react';

export function useStickToBottom<T extends HTMLElement>(dependencyKey: string | number) {
  const ref = useRef<T | null>(null);
  const lastTopRef = useRef(0);
  const [stick, setStick] = useState(true);
  const [hasNewOutput, setHasNewOutput] = useState(false);

  const scrollToBottom = useCallback(() => {
    const node = ref.current;
    if (!node) return;
    node.scrollTop = node.scrollHeight;
    lastTopRef.current = node.scrollTop;
    setStick(true);
    setHasNewOutput(false);
  }, []);

  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    if (stick) {
      node.scrollTop = node.scrollHeight;
      lastTopRef.current = node.scrollTop;
    } else {
      setHasNewOutput(true);
    }
  }, [dependencyKey, stick]);

  const onScroll = useCallback(() => {
    const node = ref.current;
    if (!node) return;
    const distance = node.scrollHeight - node.scrollTop - node.clientHeight;
    const movingUp = node.scrollTop < lastTopRef.current - 1;
    if (distance <= 48) {
      setStick(true);
      setHasNewOutput(false);
    } else if (movingUp) {
      setStick(false);
    }
    lastTopRef.current = node.scrollTop;
  }, []);

  const release = useCallback(() => setStick(false), []);

  return { ref, stick, hasNewOutput, scrollToBottom, onScroll, release };
}
