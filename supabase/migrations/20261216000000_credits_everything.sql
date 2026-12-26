-- Starter credits cover the whole app: one 2 USD pool shared by chat and voice,
-- turned on by a toggle with no disclosure step. Limits are counted per kind
-- because one spoken reply holds a chat reservation while voice segments
-- synthesize in parallel.

alter table public.credit_reservations
  add column kind text not null default 'chat' check (kind in ('chat', 'voice')),
  add column characters int check (characters >= 0);

drop index public.credit_reservations_user_recent;
create index credit_reservations_user_kind_recent
  on public.credit_reservations (user_id, kind, created_at desc);

create or replace function public.credits_starter_grant_micros() returns bigint
  language sql immutable as $$ select 2000000::bigint $$;

create function public.activate_credits() returns bigint
  language plpgsql security definer set search_path = '' as $$
declare
  v_user uuid := auth.uid();
  v_email text;
  v_balance bigint;
begin
  if v_user is null then
    raise exception 'not_signed_in';
  end if;
  select public.credits_email_key(email) into v_email
    from auth.users where id = v_user and email_confirmed_at is not null;
  if v_email is null then
    raise exception 'email_not_verified';
  end if;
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

drop function public.accept_credits(int);
drop function public.reserve_credits(uuid, bigint);
drop function public.settle_credits(uuid, bigint, int, int);
drop function public.credits_disclosure_version();
drop table public.credit_consents;

create function public.reserve_credits(p_user uuid, p_micros bigint, p_kind text default 'chat')
  returns uuid
  language plpgsql security definer set search_path = '' as $$
declare
  v_id uuid;
  v_per_minute int := case p_kind when 'voice' then 60 else 20 end;
begin
  if p_micros is null or p_micros <= 0 then
    raise exception 'invalid_amount';
  end if;
  if p_kind is null or p_kind not in ('chat', 'voice') then
    raise exception 'invalid_kind';
  end if;
  -- The row lock serializes every reservation for this user.
  perform 1 from public.credit_accounts where user_id = p_user for update;
  if not found then
    raise exception 'not_activated';
  end if;
  if (select count(*) from public.credit_reservations
      where user_id = p_user and kind = p_kind and created_at > now() - interval '1 minute')
      >= v_per_minute then
    raise exception 'rate_limited';
  end if;
  if (select count(*) from public.credit_reservations
      where user_id = p_user and kind = p_kind and settled_at is null) >= 2 then
    raise exception 'too_many_open';
  end if;
  update public.credit_accounts
    set balance_micros = balance_micros - p_micros, updated_at = now()
    where user_id = p_user and balance_micros >= p_micros;
  if not found then
    raise exception 'insufficient_credits';
  end if;
  insert into public.credit_reservations (user_id, reserved_micros, kind)
    values (p_user, p_micros, p_kind) returning id into v_id;
  return v_id;
end $$;

create function public.settle_credits(
  p_reservation uuid, p_charge bigint, p_input int, p_output int, p_characters int default null
) returns bigint
  language plpgsql security definer set search_path = '' as $$
declare
  v_user uuid;
  v_refund bigint;
  v_balance bigint;
begin
  update public.credit_reservations
    set charged_micros = least(greatest(coalesce(p_charge, reserved_micros), 0), reserved_micros),
        input_tokens = p_input, output_tokens = p_output, characters = p_characters,
        settled_at = now()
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
revoke execute on function public.activate_credits() from public, anon;
grant execute on function public.activate_credits() to authenticated;
revoke execute on function public.reserve_credits(uuid, bigint, text),
  public.settle_credits(uuid, bigint, int, int, int) from public, anon, authenticated;
grant execute on function public.reserve_credits(uuid, bigint, text),
  public.settle_credits(uuid, bigint, int, int, int) to service_role;
