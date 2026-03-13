import { a } from './cycle_a';

export function b(): string {
  return a() + " from b";
}
