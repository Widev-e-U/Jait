import type { SteeringController, SteeringMessage } from "../tools/agent-loop.js";

/** Internal notices already carry their system notification text. */
export function formatProviderSteeringPrompt(message: SteeringMessage): string {
  return message.hidden ? message.message : `[STEERING] ${message.message}`;
}

/** Sends FIFO guidance during a CLI turn, consuming only acknowledged messages. */
export class ProviderSteeringDispatcher {
  private active = false;
  private blocked = false;
  private disposed = false;
  private pending: Promise<void> | undefined;
  private readonly unsubscribe: () => void;

  constructor(
    private readonly queue: SteeringController,
    private readonly deliver: (message: string, pending: SteeringMessage) => Promise<boolean>,
    private readonly consumed: (message: SteeringMessage) => void,
    private readonly failed: (error: unknown) => void,
  ) {
    this.unsubscribe = queue.onPending(() => this.kick());
  }

  start(): void {
    if (this.disposed) return;
    this.active = true;
    this.blocked = false;
    this.kick();
  }

  /** Close the turn boundary before draining fallback; an in-flight ack owns its message. */
  async pause(): Promise<void> {
    this.active = false;
    await this.pending;
  }

  dispose(): void {
    this.active = false;
    this.disposed = true;
    this.unsubscribe();
  }

  private kick(): void {
    if (!this.active || this.blocked || this.pending || this.disposed || !this.queue.hasPending) return;
    // Defer until sendTurn has placed the prompt on the ACP connection.
    this.pending = Promise.resolve().then(async () => {
      while (this.active && !this.disposed) {
        const message = this.queue.peek();
        if (!message) break;
        let accepted = false;
        try {
          accepted = await this.deliver(formatProviderSteeringPrompt(message), message);
        } catch (error) {
          this.failed(error);
        }
        if (!accepted) {
          this.blocked = true;
          break;
        }
        const removed = this.queue.consume(message);
        // Delivered but still at the head: re-delivering would tight-loop
        // against the provider. Block instead, retaining it for the
        // turn-boundary FIFO fallback like a rejected delivery.
        if (!removed && this.queue.peek() === message) {
          this.blocked = true;
          break;
        }
        if (removed && !this.disposed) this.consumed(message);
      }
    }).finally(() => {
      this.pending = undefined;
      this.kick();
    });
  }
}
