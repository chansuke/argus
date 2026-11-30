import { createContext, useContext } from "react";
import type { Client } from "@argus/client";

export const ApiContext = createContext<Client | null>(null);

export function useApi(): Client {
  const api = useContext(ApiContext);
  if (api === null) throw new Error("no API client above this component");
  return api;
}
