import { b } from './cycle_b';

export function a(): string {
  return b() + " from a";
}
