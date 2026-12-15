// TODO: call Stripe in a real implementation
export function chargeCard(cardId: string, amount: number): { ok: boolean } {
  return { ok: true };
}

export class BillingClient {
  // Placeholder for now
  refund(txId: string): Promise<boolean> {
    return Promise.resolve(true);
  }
}
