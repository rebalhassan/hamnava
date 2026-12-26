import { createClient } from "@supabase/supabase-js";
import { assert, assertEquals } from "@std/assert";

const admin = createClient(Deno.env.get("API_URL")!, Deno.env.get("SERVICE_ROLE_KEY")!, {
  auth: { persistSession: false },
});

async function userWithBalance(micros: number): Promise<string> {
  const email = `race-${crypto.randomUUID()}@example.com`;
  const { data, error } = await admin.auth.admin.createUser({ email, email_confirm: true });
  if (error) throw error;
  const id = data.user.id;
  await admin.from("credit_accounts").insert({ user_id: id, balance_micros: micros }).throwOnError();
  return id;
}

async function balance(id: string): Promise<number> {
  const { data } = await admin.from("credit_accounts").select("balance_micros").eq("user_id", id).single().throwOnError();
  return Number(data!.balance_micros);
}

Deno.test("parallel reservations never overdraw", async () => {
  const id = await userWithBalance(1_000_000);
  const results = await Promise.all(
    Array.from({ length: 40 }, () => admin.rpc("reserve_credits", { p_user: id, p_micros: 600_000 })),
  );
  const ok = results.filter((r) => !r.error);
  assertEquals(ok.length, 1);
  for (const r of results.filter((r) => r.error)) {
    assert(/insufficient_credits|too_many_open/.test(r.error!.message), r.error!.message);
  }
  assertEquals(await balance(id), 400_000);
});

Deno.test("parallel settles refund exactly once", async () => {
  const id = await userWithBalance(1_000_000);
  const { data: reservation } = await admin.rpc("reserve_credits", { p_user: id, p_micros: 500_000 }).throwOnError();
  await Promise.all(
    Array.from({ length: 20 }, () =>
      admin.rpc("settle_credits", { p_reservation: reservation, p_charge: 100_000, p_input: 1, p_output: 1 })
    ),
  );
  assertEquals(await balance(id), 900_000);
});

Deno.test("parallel chat and voice reservations share one balance exactly", async () => {
  const id = await userWithBalance(2_000_000);
  const results = await Promise.all(
    Array.from({ length: 40 }, (_, i) =>
      admin.rpc("reserve_credits", { p_user: id, p_micros: 600_000, p_kind: i % 2 ? "voice" : "chat" })
    ),
  );
  const ok = results.filter((r) => !r.error).length;
  assertEquals(ok, 3);
  assertEquals(await balance(id), 2_000_000 - ok * 600_000);
});
