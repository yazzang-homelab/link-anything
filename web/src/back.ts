/** Closes something and returns true, or returns false if there is nothing to close. */
type BackHandler = () => boolean;

/**
 * What the Back button of a phone did: `closed` something, or found nothing left to close. Then the app
 * may leave: `leave` at once, or `ask` first because a PC is connected.
 */
type BackResult = 'closed' | 'ask' | 'leave';

declare global {
  interface Window {
    /** The Android app calls this when Back is pressed. */
    linkAnythingBack?: () => BackResult;
  }
}

const handlers: BackHandler[] = [];

/** The handler added last is asked first. Returns a function that takes it away again. */
export function onBack(handler: BackHandler): () => void {
  handlers.push(handler);
  return () => {
    const index = handlers.lastIndexOf(handler);
    if (index >= 0) handlers.splice(index, 1);
  };
}

export function installBack(isConnected: () => boolean): void {
  window.linkAnythingBack = () => {
    if ([...handlers].reverse().some((handler) => handler())) return 'closed';
    return isConnected() ? 'ask' : 'leave';
  };
}
