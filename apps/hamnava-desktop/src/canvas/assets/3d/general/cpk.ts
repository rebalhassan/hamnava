// Element data for the molecule and crystal builders: Jmol/CPK colours, covalent radii (Cordero 2008) and van der
// Waals radii (Bondi 1964; Alvarez 2013 for Ca and Fe), both in metres. Po is here for the simple-cubic lattice.
export const ELEMENTS: Record<string, { color: string; covalent: number; vdw: number }> = {
  H: { color: "#ffffff", covalent: 31e-12, vdw: 120e-12 },
  He: { color: "#d9ffff", covalent: 28e-12, vdw: 140e-12 },
  Li: { color: "#cc80ff", covalent: 128e-12, vdw: 182e-12 },
  B: { color: "#ffb5b5", covalent: 84e-12, vdw: 192e-12 },
  C: { color: "#909090", covalent: 76e-12, vdw: 170e-12 },
  N: { color: "#3050f8", covalent: 71e-12, vdw: 155e-12 },
  O: { color: "#ff0d0d", covalent: 66e-12, vdw: 152e-12 },
  F: { color: "#90e050", covalent: 57e-12, vdw: 147e-12 },
  Ne: { color: "#b3e3f5", covalent: 58e-12, vdw: 154e-12 },
  Na: { color: "#ab5cf2", covalent: 166e-12, vdw: 227e-12 },
  Mg: { color: "#8aff00", covalent: 141e-12, vdw: 173e-12 },
  Si: { color: "#f0c8a0", covalent: 111e-12, vdw: 210e-12 },
  P: { color: "#ff8000", covalent: 107e-12, vdw: 180e-12 },
  S: { color: "#ffff30", covalent: 105e-12, vdw: 180e-12 },
  Cl: { color: "#1ff01f", covalent: 102e-12, vdw: 175e-12 },
  Ar: { color: "#80d1e3", covalent: 106e-12, vdw: 188e-12 },
  K: { color: "#8f40d4", covalent: 203e-12, vdw: 275e-12 },
  Ca: { color: "#3dff00", covalent: 176e-12, vdw: 231e-12 },
  Fe: { color: "#e06633", covalent: 132e-12, vdw: 204e-12 },
  Cu: { color: "#c88033", covalent: 132e-12, vdw: 140e-12 },
  Zn: { color: "#7d80b0", covalent: 122e-12, vdw: 139e-12 },
  Br: { color: "#a62929", covalent: 120e-12, vdw: 185e-12 },
  I: { color: "#940094", covalent: 139e-12, vdw: 198e-12 },
  Po: { color: "#ab5c00", covalent: 140e-12, vdw: 197e-12 },
};

/** The element's data, or an Error that lists the known symbols. */
export function element(symbol: string): { color: string; covalent: number; vdw: number } {
  const e = Object.prototype.hasOwnProperty.call(ELEMENTS, symbol) ? ELEMENTS[symbol] : undefined;
  if (!e) throw new Error(`unknown element "${String(symbol)}": use one of ${Object.keys(ELEMENTS).join(" ")}`);
  return e;
}
