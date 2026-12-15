import { BillingClient, chargeCard } from "./billing.js";

export async function checkout(cardId: string, amount: number, txId: string): Promise<boolean> {
  const charge = chargeCard(cardId, amount);
  const client = new BillingClient();
  const refunded = await client.refund(txId);
  return charge.ok && refunded;
}
