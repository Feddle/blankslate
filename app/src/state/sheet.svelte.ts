/** Whether the Erase sheet is open, the lines about devices dropped from the selection, and the simulated result. */
export const sheet = $state<{ open: boolean; notes: string[]; simulated: boolean }>({ open: false, notes: [], simulated: false });
