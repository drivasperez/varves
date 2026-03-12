// Math utilities with various complexity patterns

export function fibonacci(n: number): number {
  // while (+1+0=1), if (+1+1=2) = total 3
  let a = 0, b = 1;
  while (n > 0) {
    if (n % 2 === 1) {
      [a, b] = [b, a + b];
    }
    n--;
  }
  return a;
}

export function deeplyNested(data: any[]): any {
  // for (+1+0=1), if (+1+1=2), for-of (+1+2=3), if (+1+3=4), ternary (+1+4=5) = total 15
  // Also: arrow inside = nesting +1
  const results: any[] = [];
  for (let i = 0; i < data.length; i++) {
    if (data[i] != null) {
      for (const item of data[i]) {
        if (item.active) {
          const label = item.name ? item.name : 'unknown';
          results.push(label);
        }
      }
    }
  }
  return results;
}

// Arrow with logical operators
export const isValid = (x: any): boolean => {
  // &&: +1+0=1, ||: +1+0=1 = total 2
  return (x != null && x.value > 0) || x.fallback;
};

export function withTryCatch(fn: () => any): any {
  // try/catch: catch +1+0=1, if +1+1=2 = total 3
  try {
    return fn();
  } catch (e) {
    if (e instanceof Error) {
      console.error(e.message);
    }
    return null;
  }
}

export function switchExample(status: string): number {
  // switch +1+0=1
  switch (status) {
    case 'active': return 1;
    case 'inactive': return 0;
    case 'pending': return -1;
    default: return -2;
  }
}
