'use client';

import { useState } from "react";
import { AccountForm } from "./AccountForm";
import { AccountTable } from "./AccountTable";
import { ChaosTrigger } from "./ChaosTrigger";
import { TransferForm } from "./TransferForm";

export function LiveLedgerPanel() {
  const [refreshKey, setRefreshKey] = useState(0);

  const refresh = (): void => {
    setRefreshKey((prev) => prev + 1);
  };

  return (
    <div className="space-y-4">
      <AccountForm onSuccess={refresh} />
      <TransferForm onSuccess={refresh} />
      <AccountTable refreshKey={refreshKey} />
      <ChaosTrigger />
    </div>
  );
}
