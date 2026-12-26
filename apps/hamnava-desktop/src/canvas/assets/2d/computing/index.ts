// The computing domain's 2D assets. Add each new asset module here; registry.ts picks the list up.
import type { Asset2d } from "../../asset";
import { asset as dataStack } from "./data-stack";
import { asset as network } from "./network";
import { asset as packet } from "./packet";
import { asset as queue } from "./queue";
import { asset as sequence } from "./sequence";
import { asset as stateMachine } from "./state-machine";
import { asset as tree } from "./tree";

export const ASSETS: readonly Asset2d[] = [network, sequence, dataStack, queue, tree, stateMachine, packet];
