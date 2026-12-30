%% Only these two GitHub reads are available to the program. Keep the
%% bearer token, raw responses and transport diagnostics out of the audit.
-module(github).
-export([pull_request/1, check_runs/1]).

-define(API, "https://api.github.com/repos/no-materials/hird").
-define(WEB, "https://github.com/no-materials/hird/").

pull_request(#{number := none}) ->
    case string:to_integer(os:getenv("HIRD_PR_NUMBER", "")) of
        {N, []} -> pull_request(#{number => {some, N}});
        _ -> fail(invalid_number)
    end;
pull_request(#{number := {some, N}}) when N > 0 ->
    Url = <<?WEB, "pull/", (integer_to_binary(N))/binary>>,
    case get_json("/pulls/" ++ integer_to_list(N)) of
        #{<<"number">> := N, <<"html_url">> := Url, <<"head">> := #{<<"sha">> := Sha}} ->
            validate_sha(Sha),
            #{number => N, url => Url, sha => Sha};
        _ -> fail(invalid_response)
    end;
pull_request(_) -> fail(invalid_number).

validate_sha(Sha) when is_binary(Sha), byte_size(Sha) =:= 40 ->
    case re:run(Sha, "^[0-9a-f]{40}$", [{capture, none}]) of
        match -> ok;
        nomatch -> fail(invalid_response)
    end;
validate_sha(_) -> fail(invalid_response).

check_runs(#{sha := Sha}) ->
    validate_sha(Sha),
    Path = "/commits/" ++ binary_to_list(Sha) ++ "/check-runs?filter=latest&per_page=100",
    %% Refuse an empty or truncated snapshot, including another page.
    case get_json(Path) of
        #{<<"total_count">> := Count, <<"check_runs">> := Runs}
          when Count > 0, length(Runs) =:= Count ->
            classify([check(Run, Sha) || Run <- Runs]);
        _ -> fail(invalid_response)
    end.

check(#{<<"head_sha">> := Sha, <<"name">> := Name, <<"html_url">> := <<?WEB, Rest/binary>> = Url,
        <<"status">> := Status, <<"conclusion">> := Conclusion}, Sha)
  when is_binary(Name), byte_size(Name) > 0, byte_size(Rest) > 0 ->
    Result = case {Status, Conclusion} of
        {<<"completed">>, C} when is_binary(C), byte_size(C) > 0 -> C;
        {S, null} when S =:= <<"queued">>; S =:= <<"in_progress">>; S =:= <<"pending">>;
                       S =:= <<"requested">>; S =:= <<"waiting">> -> <<"pending">>;
        _ -> fail(invalid_response)
    end,
    #{name => Name, url => Url, conclusion => Result};
check(_, _) -> fail(invalid_response).

classify(Runs) ->
    Failed = [R || #{conclusion := C} = R <- Runs, C =:= <<"failure">> orelse C =:= <<"timed_out">>],
    case Failed of
        [] ->
            case [R || #{conclusion := C} = R <- Runs, C =/= <<"success">>] of
                [] -> {passed, Runs};
                Other -> {incomplete, Other}
            end;
        _ -> {failed, Failed}
    end.

get_json(Path) ->
    Headers = [{"user-agent", "hird"}, {"accept", "application/vnd.github+json"}],
    Auth = case os:getenv("HIRD_GITHUB_TOKEN", "") of
        "" -> Headers;
        Token -> [{"authorization", "Bearer " ++ Token} | Headers]
    end,
    {ok, _} = application:ensure_all_started(ssl),
    {ok, _} = application:ensure_all_started(inets),
    Options = [{ssl, httpc:ssl_verify_host_options(true)}, {autoredirect, false}, {timeout, 10000}],
    case httpc:request(get, {?API ++ Path, Auth}, Options, [{body_format, binary}]) of
        {ok, {{_, 200, _}, _, Body}} ->
            try json:decode(Body) catch error:_ -> fail(invalid_response) end;
        {ok, {{_, Status, _}, _, _}} -> fail({http_status, Status});
        {error, _} -> fail(unavailable)
    end.

fail(Error) -> throw({hird_exn, Error}).
