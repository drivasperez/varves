// Main entry point
import { greet } from './utils/greet';
import { Button } from './components/Button';

const name: string = "world";
console.log(greet(name));

export function main(): void {
  if (process.env.NODE_ENV === 'production') {
    console.log('Production mode');
  } else {
    console.log('Development mode');
  }
}
