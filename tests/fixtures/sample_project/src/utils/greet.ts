// Greeting utility

export function greet(name: string): string {
  return `Hello, ${name}!`;
}

export function complexGreet(name: string, options: any): string {
  // Cognitive complexity example:
  // if (+1+0=1), for (+1+1=2), if (+1+2=3), else if (+1), else (+1) = total 8
  if (options.formal) {
    for (let i = 0; i < options.repeat; i++) {
      if (options.loud) {
        return `HELLO, ${name.toUpperCase()}!`;
      } else if (options.quiet) {
        return `hello, ${name.toLowerCase()}`;
      } else {
        return `Hello, ${name}`;
      }
    }
  }
  return name;
}
