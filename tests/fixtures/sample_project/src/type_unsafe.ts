// @ts-ignore
const x = (1 as any) as string;
const y = document.getElementById("app")!.textContent;
// @ts-expect-error
const z: number = "hello";
