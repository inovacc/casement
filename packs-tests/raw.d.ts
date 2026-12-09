// A file's text, as Vite hands it to a test with the `?raw` suffix.
declare module "*?raw" {
  const text: string;
  export default text;
}
