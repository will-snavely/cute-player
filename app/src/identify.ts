// Identify: a monitor's number and name, shown on it for a few seconds
// (the native side sets window.__identify and closes the window).
interface Identify {
  number: number;
  name: string;
  size: string;
  primary: boolean;
}

const data = (window as unknown as { __identify?: Identify }).__identify;
const set = (id: string, text: string) => {
  const el = document.getElementById(id);
  if (el) el.textContent = text;
};
set("number", String(data?.number ?? "?"));
set("name", data?.name || "(unnamed monitor)");
set("size", data ? `${data.size}${data.primary ? " · primary" : ""}` : "");
