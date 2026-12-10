export const run: (command: string, vaultPath: string) => Promise<string>;
export const networkChanged: () => void;
export const diagnostics: () => string;

export const diagnosticsEnable: (enabled: boolean) => void;
