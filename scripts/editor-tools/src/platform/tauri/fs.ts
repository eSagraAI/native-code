// Native build stub: the editor bundle only needs basename in QuickJS.
export const basename = (path: string): string =>
  path.replace(/\\/g, "/").replace(/\/+$/, "").split("/").pop() || "/";
