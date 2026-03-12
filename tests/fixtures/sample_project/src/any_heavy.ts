// File with many `any` annotations to test any_count

let a: any = 1;
let b: any = "hello";
let c: any = true;

function processData(input: any): any {
  const result: any = input;
  return result;
}

function moreAny(x: any, y: any): any {
  return x + y;
}

// Total any annotations: a(1) + b(1) + c(1) + input(1) + return(1) + result(1) + x(1) + y(1) + return(1) = 9
