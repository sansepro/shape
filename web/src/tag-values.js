// Xray's email is an opaque identifier, not necessarily an email address.
// Preserve case, spaces inside identifiers and leading zeroes.
export function appendTags(values, text) {
  const additions=text.split(/[\n\r,;]+/).map(v=>v.trim()).filter(Boolean);
  return [...new Set([...values,...additions])];
}
