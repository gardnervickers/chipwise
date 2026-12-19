import { num } from './format.ts';

export const point3 = (value: any): value is [number, number, number] =>
  Array.isArray(value) && value.length === 3 && value.every(Number.isFinite);

export const pointFrame = (frame: any) => point3(frame?.originModel)
  && Array.isArray(frame.rotation) && frame.rotation.length === 3 && frame.rotation.every(point3);

export function finishPoint(value: any) {
  const point = value?.point ?? value;
  return point3(point) ? point : null;
}

export function pointText(point: [number, number, number]) {
  return point.map((v, i) => `${'XYZ'[i]} ${num(v, 3)}`).join(' · ') + ' mm';
}
