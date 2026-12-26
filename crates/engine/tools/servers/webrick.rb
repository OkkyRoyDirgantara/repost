# Default settings of WEBrick: webrick.rb <port> <folder>
require "webrick"
quiet = WEBrick::Log.new($stderr, WEBrick::Log::FATAL)
WEBrick::HTTPServer.new(BindAddress: "127.0.0.1", Port: ARGV[0].to_i, DocumentRoot: ARGV[1],
                        Logger: quiet, AccessLog: []).start
