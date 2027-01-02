export const runVoice: (command: string, directory: string) => Promise<string>;
export const renderVoice: (command: string, directory: string) => Promise<ArrayBuffer>;
export const run: (command: string, vaultPath: string) => Promise<string>;
export const networkChanged: () => void;
export const diagnostics: () => string;

export const diagnosticsEnable: (enabled: boolean) => void;
