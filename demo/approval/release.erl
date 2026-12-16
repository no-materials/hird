%% Offline deployment backend. Only the API is available.
-module(release).
-export([deploy/1]).

deploy(#{service := <<"api">>}) -> <<"deployed api">>;
deploy(_) -> throw({hird_exn, unavailable}).
