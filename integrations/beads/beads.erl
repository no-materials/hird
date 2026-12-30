-module(beads).
-export([read_work/1]).

%% Let bd resolve the workspace and explain the entire queue in one read.
read_work(#{}) ->
    Args = ["--readonly", "--sandbox", "ready", "--explain", "--json"],
    Bd = case os:find_executable("bd") of
        false -> fail(unavailable);
        Path -> Path
    end,
    Port = try open_port({spawn_executable, Bd}, [binary, exit_status, {args, Args}])
           catch error:_ -> fail(unavailable) end,
    Body = collect(Port, [], erlang:monotonic_time(millisecond) + 10000),
    Response = try json:decode(Body) catch error:_ -> fail(invalid_response) end,
    work(Response).

collect(Port, Chunks, Deadline) ->
    Remaining = Deadline - erlang:monotonic_time(millisecond),
    Remaining > 0 orelse timeout(Port),
    receive
        {Port, {data, Chunk}} -> collect(Port, [Chunk | Chunks], Deadline);
        {Port, {exit_status, 0}} -> iolist_to_binary(lists:reverse(Chunks));
        {Port, {exit_status, _}} -> fail(unavailable)
    after Remaining -> timeout(Port)
    end.

timeout(Port) ->
    catch port_close(Port),
    fail(unavailable).

%% Only project fields needed in the audit. Missing rows must not look like
%% an empty queue, and a partial blocker list must not look complete.
work(#{<<"schema_version">> := 1, <<"ready">> := Ready, <<"blocked">> := Blocked,
       <<"summary">> := #{<<"total_ready">> := R, <<"total_blocked">> := B}})
  when length(Ready) =:= R, length(Blocked) =:= B ->
    #{ready => [issue(I) || I <- Ready], blocked => [blocked(I) || I <- Blocked]};
work(_) -> fail(invalid_response).

issue(#{<<"id">> := Id, <<"title">> := Title})
  when is_binary(Id), byte_size(Id) > 0, is_binary(Title), byte_size(Title) > 0 ->
    #{id => Id, title => Title};
issue(_) -> fail(invalid_response).

blocked(#{<<"blocked_by">> := Blockers, <<"blocked_by_count">> := N} = I)
  when length(Blockers) =:= N, N > 0 ->
    #{issue => issue(I), blocked_by => [blocker(B) || B <- Blockers]};
blocked(_) -> fail(invalid_response).

blocker(#{<<"status">> := Status} = B) when is_binary(Status), byte_size(Status) > 0 ->
    (issue(B))#{status => Status};
blocker(_) -> fail(invalid_response).

fail(Error) -> throw({hird_exn, Error}).
