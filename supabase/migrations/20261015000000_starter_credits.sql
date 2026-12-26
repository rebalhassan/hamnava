-- Starter credits. Balances change only inside the security-definer
-- functions below; no client role can write any of these tables.

create table public.credit_accounts (
  user_id uuid primary key references auth.users (id) on delete cascade,
  balance_micros bigint not null default 0 check (balance_micros >= 0),
  updated_at timestamptz not null default now()
);

create table public.credit_consents (
  user_id uuid primary key references auth.users (id) on delete cascade,
  disclosure_version int not null,
  accepted_at timestamptz not null default now()
);

-- Keyed by normalized email with no FK: deleting and re-creating an
-- account must not earn a second grant.
create table public.credit_grants (
  email text primary key,
  user_id uuid not null,
  micros bigint not null check (micros > 0),
  granted_at timestamptz not null default now()
);

create table public.credit_reservations (
  id uuid primary key default gen_random_uuid(),
  user_id uuid not null references auth.users (id) on delete cascade,
  reserved_micros bigint not null check (reserved_micros > 0),
  charged_micros bigint check (charged_micros between 0 and reserved_micros),
  input_tokens int,
  output_tokens int,
  created_at timestamptz not null default now(),
  settled_at timestamptz
);
create index credit_reservations_user_recent
  on public.credit_reservations (user_id, created_at desc);

alter table public.credit_accounts enable row level security;
alter table public.credit_consents enable row level security;
alter table public.credit_grants enable row level security;
alter table public.credit_reservations enable row level security;

revoke all on public.credit_accounts, public.credit_consents,
  public.credit_grants, public.credit_reservations from public, anon, authenticated;
grant select on public.credit_accounts to authenticated;
create policy "read own balance" on public.credit_accounts
  for select to authenticated using ((select auth.uid()) = user_id);

create function public.credits_disclosure_version() returns int
  language sql immutable as $$ select 1 $$;

create function public.credits_starter_grant_micros() returns bigint
  language sql immutable as $$ select 500000::bigint $$;

create function public.credits_email_key(p_email text) returns text
  language sql immutable as $$
  select case
    when split_part(lower(p_email), '@', 2) in ('gmail.com', 'googlemail.com')
      then replace(split_part(split_part(lower(p_email), '@', 1), '+', 1), '.', '') || '@gmail.com'
    else split_part(split_part(lower(p_email), '@', 1), '+', 1) || '@' || split_part(lower(p_email), '@', 2)
  end
$$;

create function public.accept_credits(p_version int) returns bigint
  language plpgsql security definer set search_path = '' as $$
declare
  v_user uuid := auth.uid();
  v_email text;
  v_balance bigint;
begin
  if v_user is null then
    raise exception 'not_signed_in';
  end if;
  if p_version is distinct from public.credits_disclosure_version() then
    raise exception 'stale_disclosure';
  end if;
  select public.credits_email_key(email) into v_email
    from auth.users where id = v_user and email_confirmed_at is not null;
  if v_email is null then
    raise exception 'email_not_verified';
  end if;
  insert into public.credit_consents (user_id, disclosure_version)
    values (v_user, p_version)
    on conflict (user_id) do update
      set disclosure_version = excluded.disclosure_version, accepted_at = now();
  insert into public.credit_accounts (user_id) values (v_user) on conflict do nothing;
  insert into public.credit_grants (email, user_id, micros)
    values (v_email, v_user, public.credits_starter_grant_micros())
    on conflict (email) do nothing;
  if found then
    update public.credit_accounts
      set balance_micros = balance_micros + public.credits_starter_grant_micros(), updated_at = now()
      where user_id = v_user;
  end if;
  select balance_micros into v_balance from public.credit_accounts where user_id = v_user;
  return v_balance;
end $$;

create function public.reserve_credits(p_user uuid, p_micros bigint) returns uuid
  language plpgsql security definer set search_path = '' as $$
declare
  v_id uuid;
begin
  if p_micros is null or p_micros <= 0 then
    raise exception 'invalid_amount';
  end if;
  -- The row lock serializes every reservation for this user.
  perform 1 from public.credit_accounts where user_id = p_user for update;
  if not found or not exists (
    select 1 from public.credit_consents
    where user_id = p_user and disclosure_version = public.credits_disclosure_version()
  ) then
    raise exception 'no_consent';
  end if;
  if (select count(*) from public.credit_reservations
      where user_id = p_user and created_at > now() - interval '1 minute') >= 20 then
    raise exception 'rate_limited';
  end if;
  if (select count(*) from public.credit_reservations
      where user_id = p_user and settled_at is null) >= 2 then
    raise exception 'too_many_open';
  end if;
  update public.credit_accounts
    set balance_micros = balance_micros - p_micros, updated_at = now()
    where user_id = p_user and balance_micros >= p_micros;
  if not found then
    raise exception 'insufficient_credits';
  end if;
  insert into public.credit_reservations (user_id, reserved_micros)
    values (p_user, p_micros) returning id into v_id;
  return v_id;
end $$;

create function public.settle_credits(
  p_reservation uuid, p_charge bigint, p_input int, p_output int
) returns bigint
  language plpgsql security definer set search_path = '' as $$
declare
  v_user uuid;
  v_refund bigint;
  v_balance bigint;
begin
  update public.credit_reservations
    set charged_micros = least(greatest(coalesce(p_charge, reserved_micros), 0), reserved_micros),
        input_tokens = p_input, output_tokens = p_output, settled_at = now()
    where id = p_reservation and settled_at is null
    returning user_id, reserved_micros - charged_micros into v_user, v_refund;
  if not found then
    return null;
  end if;
  update public.credit_accounts
    set balance_micros = balance_micros + v_refund, updated_at = now()
    where user_id = v_user
    returning balance_micros into v_balance;
  return v_balance;
end $$;

-- Supabase's default privileges grant EXECUTE to anon/authenticated; undo that.
revoke execute on function public.accept_credits(int) from public, anon;
grant execute on function public.accept_credits(int) to authenticated;
revoke execute on function public.reserve_credits(uuid, bigint),
  public.settle_credits(uuid, bigint, int, int) from public, anon, authenticated;
grant execute on function public.reserve_credits(uuid, bigint),
  public.settle_credits(uuid, bigint, int, int) to service_role;
