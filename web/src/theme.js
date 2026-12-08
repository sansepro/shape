// Local UI preference, independent of account credentials and server settings.
export const THEME_KEY='shape.theme';
export const normalizeTheme=value=>value==='light'?'light':'dark';
export function readTheme(storage){
  try{return normalizeTheme((storage??globalThis.localStorage)?.getItem(THEME_KEY))}catch{return 'dark'}
}
export function applyTheme(value,root,storage){
  const theme=normalizeTheme(value);
  const target=root??globalThis.document?.documentElement;
  if(target)target.dataset.theme=theme;
  try{(storage??globalThis.localStorage)?.setItem(THEME_KEY,theme)}catch{/* private browsing or disabled storage */}
  return theme;
}
export function initializeTheme(){return applyTheme(readTheme())}
