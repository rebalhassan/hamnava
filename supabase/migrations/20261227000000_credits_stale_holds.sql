-- A hold that is never settled (the proxy died, or could not reach the database)
-- used to count as open for good, so two of them locked the user out. The proxy
-- ends every request within minutes, so an older hold cannot still be running.
-- The credits it reserved stay charged: the upstream call may have been billed.
create or replace function public.reserve_credits(p_user uuid, p_micros bigint, p_kind text default 'chat')
  returns uuid
  language plpgsql security definer set search_path = '' as $$
declare
  v_id uuid;
  v_per_minute int := case p_kind when 'voice' then 60 when 'search' then 30 else 20 end;
begin
  if p_micros is null or p_micros <= 0 then
    raise exception 'invalid_amount';
  end if;
  if p_kind is null or p_kind not in ('chat', 'voice', 'search') then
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
      where user_id = p_user and kind = p_kind and settled_at is null
        and created_at > now() - interval '15 minutes') >= 2 then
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

-- create or replace keeps the grants; restate them so this file stands alone.
revoke execute on function public.reserve_credits(uuid, bigint, text) from public, anon, authenticated;
grant execute on function public.reserve_credits(uuid, bigint, text) to service_role;
