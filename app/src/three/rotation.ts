import { Euler, MathUtils, Matrix4 } from "three";
import type { Vec3 } from "../api/types";

/** Part rotation as the engine applies it: about X, then Y, then Z. */
export const rotation = (r: Vec3) => new Matrix4().makeRotationFromEuler(new Euler(...(r.map(MathUtils.degToRad) as Vec3), "ZYX"));
