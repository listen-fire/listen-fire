// A prompt file is taken in as its text: by esbuild's text loader when the
// component is built, and by markdown_text.cjs under jest.
declare module '*.md' {
  const text: string;
  export default text;
}
