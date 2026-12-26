// Suggestions for a name the model got slightly wrong: a part, an anchor, a kit call.

function distance(a: string, b: string): number {
  let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const row = [i];
    for (let j = 1; j <= b.length; j++) {
      row[j] = Math.min(prev[j] + 1, row[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    }
    prev = row;
  }
  return prev[b.length];
}

/** The options closest to `name` (ignoring case), closest first: near misspellings and names that contain it. */
export function nearest(name: string, options: readonly string[], max = 3): string[] {
  const n = String(name).toLowerCase();
  const limit = Math.max(2, Math.floor(n.length / 3));
  return options
    .map((option) => {
      const o = option.toLowerCase();
      const d = distance(n, o);
      const inside = n.length >= 3 && (o.includes(n) || n.includes(o));
      return { option, d: inside ? Math.min(d, limit) : d, ok: d <= limit || inside };
    })
    .filter((s) => s.ok)
    .sort((a, b) => a.d - b.d)
    .slice(0, max)
    .map((s) => s.option);
}

/** "did you mean a, b? " for `name` among `options`, or "" when nothing is close. */
export function hint(name: string, options: readonly string[]): string {
  const close = nearest(name, options);
  return close.length > 0 ? `did you mean ${close.join(", ")}? ` : "";
}

// Probes that runtimes and libraries make on any object; answering them with an error would break them.
const PROBES = new Set(["then", "toJSON", "constructor"]);

/** `api` with a clear error, naming the nearest key, when code reads a key it does not have. */
export function strict<T extends object>(api: T, what: string): T {
  return new Proxy(api, {
    get(target, key, receiver) {
      if (typeof key !== "string" || key in target || PROBES.has(key) || !/^[a-z][A-Za-z0-9]*$/.test(key)) {
        return Reflect.get(target, key, receiver) as unknown;
      }
      const all = Object.keys(target);
      throw new Error(`no ${what} "${key}": ${hint(key, all)}${what}s: ${all.join(", ")}`);
    },
  });
}
