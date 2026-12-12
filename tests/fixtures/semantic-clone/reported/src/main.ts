import { formatPrice } from "./billing/price.js";
import { showTotal } from "./cart/total.js";

console.log(formatPrice(1, "EUR"), showTotal(2, "USD"));
