export const showTotal = (value: number, unit: string): string => {
  const rounded = Math.round(value * 100) / 100;
  const [whole, cents = "00"] = rounded.toFixed(2).split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${unit} ${grouped}.${cents}`;
};
