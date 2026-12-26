// The math domain's 2D assets. Add each new asset module here; registry.ts picks the list up.
import type { Asset2d } from "../../asset";
import { asset as numberLine } from "./number-line";
import { asset as rightTriangle } from "./right-triangle";
import { asset as vector } from "./vector";
import { asset as unitCircle } from "./unit-circle";
import { asset as venn } from "./venn";

export const ASSETS: readonly Asset2d[] = [numberLine, vector, rightTriangle, venn, unitCircle];
